import assert from "node:assert/strict";
import { createServer } from "node:http";
import { mkdir, readFile } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const script = "build/runtime/async-pool-test.js";
await build({
  stdin: {
    contents:
      'export { abortRuntimeReload, beginRuntimeReload, createRuntimeController, evaluateRuntimeExpression, finalizeRuntimeReload, hotReloadRuntime, restoreRuntime, runtimeState, snapshotRuntime, snapshotRuntimeForQuickSave, startAsyncRuntimeTask } from "./web/runtime/controller.ts"; export { AdaptiveTaskPool, MAX_ASYNC_TASK_SNAPSHOT_BYTES } from "./web/runtime/async-pool.ts"; export { decodePacket, encodePacket } from "./web/runtime/protocol.ts";',
    resolveDir: process.cwd(),
    sourcefile: "async-pool-test-entry.ts",
  },
  outfile: script,
  bundle: true,
  format: "iife",
  globalName: "BreraAsyncPoolTest",
  platform: "browser",
  target: "chrome120",
  define: { __BRERA_CORE_HASH__: '"async-pool-test"' },
});

const browser = await launchChromium();
const html = await readFile("brera.html");
const server = createServer((_request, response) => {
  response.writeHead(200, {
    "content-type": "text/html; charset=utf-8",
    "cross-origin-opener-policy": "same-origin",
    "cross-origin-embedder-policy": "require-corp",
  });
  response.end(html);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
try {
  const page = await browser.newPage();
  const browserErrors = [];
  page.on("pageerror", (error) => browserErrors.push(String(error)));
  page.on("crash", () => browserErrors.push("page crashed"));
  const address = server.address();
  assert.ok(address && typeof address === "object");
  await page.goto(`http://127.0.0.1:${address.port}/`);
  await page.addScriptTag({ path: script });
  let reloadTimer;
  let rejectReload;
  const reloadTimeout = new Promise((_, reject) => { rejectReload = reject; });
  await page.exposeFunction("reloadWatchdog", (start) => {
    clearTimeout(reloadTimer);
    if (start) reloadTimer = setTimeout(() => rejectReload(new Error("async reload watchdog timed out")), 20_000);
  });
  const result = await Promise.race([page.evaluate(async () => {
    const admissionPool = new BreraAsyncPoolTest.AdaptiveTaskPool();
    admissionPool.configure({ type: "load", bundle: { profile: "emuEe", sources: [] } });
    const lease = await admissionPool.pause();
    const transferred = new Uint8Array([0, 4, 5]);
    const alias = transferred.subarray(0, 1);
    const queued = admissionPool.submitOwned(transferred.subarray(1), "UNUSED", []);
    const shared = new Uint8Array([7, 8, 9]);
    const partial = admissionPool.submitOwned(shared.subarray(1, 2), "UNUSED", []);
    const ownership = { transferred: transferred.byteLength, alias: alias.byteLength, partialBuffer: shared.byteLength };
    const queuedStatus = queued.status;
    const drained = admissionPool.cancelAllAndWait();
    await drained;
    const queuedResult = await queued.result;
    const partialResult = await partial.result;
    lease.resume();
    lease.resume();
    let snapshotAdmissionError = "";
    try {
      admissionPool.submitOwned(
        new Uint8Array(BreraAsyncPoolTest.MAX_ASYNC_TASK_SNAPSHOT_BYTES + 1),
        "UNUSED",
      );
    } catch (error) {
      snapshotAdmissionError = error instanceof Error ? error.message : String(error);
    }
    admissionPool.dispose();
    const memorySyncs = [];
    const memoryOutputs = [];
    const memoryFinished = Promise.withResolvers();
    const memoryRuntime = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        if (event.type === "outputBatch") memoryOutputs.push(...event.ops);
        if (event.type === "halt" || event.type === "fault") memoryFinished.resolve(event);
      },
    });
    const memoryPostMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.type === "sharedMemorySync") memorySyncs.push(message.entries.length);
      return memoryPostMessage.call(this, message, transfer);
    };
    try {
      await memoryRuntime.load({
        profile: "emuEe",
        sources: [{ path: "MEMORY.ERB", layer: 0, text: [
          "@SYSTEM_TITLE", 'LOCAL = ASYNC("WARM")', "ASYNCWAIT LOCAL",
          'LOCAL:1 = ASYNCMEM(1, "i32")', 'LOCAL:2 = ASYNCMEM(1, "i32")',
          'LOCAL = ASYNC("BUMP", LOCAL:2)', "ASYNCWAIT LOCAL",
          "ASYNCMEMFREE LOCAL:1", 'LOCAL = ASYNC("BUMP", LOCAL:2)', "ASYNCWAIT LOCAL",
          "PRINTFORML MEMORY={ASYNCMEMGET(LOCAL:2, 0)}", "RETURN",
          "@WARM()", "#FUNCTION", "RETURNF 0",
          "@BUMP(ARG)", "#FUNCTION", "RETURNF ASYNCMEMADD(ARG, 0, 17)",
        ].join("\n") }],
      });
      await memoryRuntime.start();
      const event = await memoryFinished.promise;
      if (event.type === "fault") throw new Error(`${event.fault.code}: ${event.fault.message}`);
    } finally {
      Worker.prototype.postMessage = memoryPostMessage;
      await memoryRuntime.dispose();
    }
    let resolveInput;
    const waiting = new Promise((resolve) => {
      resolveInput = resolve;
    });
    const runtime = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        if (event.type === "needInput") resolveInput();
      },
    });
    await runtime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/ASYNC.ERB",
          layer: 0,
          text: [
            "@SYSTEM_TITLE",
            "MONEY = 40",
            "INPUT",
            "RETURN",
            "@ADD(ARG:0)",
            "#FUNCTION",
            "RETURNF MONEY + ARG:0",
            "@NOISY()",
            "#FUNCTION",
            "PRINTL forbidden",
            "RETURNF 0",
            "@NESTED()",
            "#FUNCTION",
            'RETURNF ASYNC("ADD", 1)',
            "@INPUT_TASK()",
            "#FUNCTION",
            "INPUT",
            "RETURNF 0",
            "@SPIN()",
            "#FUNCTION",
            "WHILE 1",
            "WEND",
            "RETURNF 0",
          ].join("\n"),
        },
      ],
    });
    void runtime.start();
    await waiting;
    const asyncLoadRequests = [];
    const originalPostMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer) {
        const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
        if (request.type === "load" || request.type === "loadStreamed" || request.type === "loadArtifact") {
          asyncLoadRequests.push(request);
        }
      }
      return originalPostMessage.call(this, message, transfer);
    };
    let add;
    try {
      add = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "ADD", [
        { type: "int", value: 2n },
      ]);
      await add.result;
    } finally {
      Worker.prototype.postMessage = originalPostMessage;
    }
    let releaseRun;
    const gatePostMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer && !releaseRun) {
        const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
        if (request.type === "taskRun") {
          const worker = this;
          releaseRun = () => gatePostMessage.call(worker, message, transfer);
          return;
        }
      }
      return gatePostMessage.call(this, message, transfer);
    };
    let gatedCancellation;
    try {
      const task = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "SPIN");
      while (!releaseRun) await new Promise((resolve) => setTimeout(resolve, 0));
      const runningStatus = task.status;
      task.cancel();
      const early = await Promise.race([task.result, new Promise((resolve) => setTimeout(() => resolve(null), 30))]);
      releaseRun();
      gatedCancellation = { runningStatus, early, result: await task.result };
    } finally {
      Worker.prototype.postMessage = gatePostMessage;
    }
    const noisy = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "NOISY");
    const missing = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "MISSING");
    const nested = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "NESTED");
    const input = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "INPUT_TASK");
    const cancelled = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "SPIN");
    cancelled.cancel();
    const directSnapshot = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "SPIN");
    let directSnapshotError = "";
    try {
      await BreraAsyncPoolTest.snapshotRuntime(runtime);
    } catch (error) {
      directSnapshotError = error.message;
    }
    directSnapshot.cancel();
    const streamedCompileRuntime = BreraAsyncPoolTest.createRuntimeController();
    const streamedCompileBundle = (value) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/ASYNC-COMPILE-CANCEL.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          `MONEY = ${value}`,
          "RETURN",
          "@ADD(ARG:0)",
          "#FUNCTION",
          "RETURNF MONEY + ARG:0",
        ].join("\n"),
      }],
    });
    await streamedCompileRuntime.load(streamedCompileBundle(40));
    await streamedCompileRuntime.load(streamedCompileBundle(41));
    const streamedCompilePostMessage = Worker.prototype.postMessage;
    let streamedCompileId = 0;
    let streamedCompileWorker = null;
    let blockedSourceTransfer = false;
    let compileCancelId = 0;
    Worker.prototype.postMessage = function (message, transfer) {
      if (!streamedCompileWorker && message?.compileSourceCount === 1) {
        const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
        if (request.sources?.[0]?.path === "ERB/ASYNC-COMPILE-CANCEL.ERB") {
          streamedCompileWorker = this;
          streamedCompileId = message.id;
        }
      }
      if ((message?.type === "compileSourceChunk" || message?.type === "compileSourceBatch")
        && this === streamedCompileWorker && message.id === streamedCompileId && !blockedSourceTransfer) {
        blockedSourceTransfer = true;
        return;
      }
      if (message?.type === "compileCancel" && this === streamedCompileWorker && message.id === streamedCompileId) {
        compileCancelId = message.id;
      }
      return streamedCompilePostMessage.call(this, message, transfer);
    };
    let streamedCompileResult;
    let reusedSlotResult;
    try {
      const noiseUrl = URL.createObjectURL(new Blob(["self.onmessage = () => {}"], { type: "text/javascript" }));
      const noise = new Worker(noiseUrl);
      URL.revokeObjectURL(noiseUrl);
      try {
        const packet = BreraAsyncPoolTest.encodePacket({ request: { type: "loadStreamed", sources: [{ path: "ERB/OTHER.ERB" }] } }).slice().buffer;
        noise.postMessage({ id: 1, packet, compileSourceCount: 1 }, [packet]);
        noise.postMessage({ type: "compileSourceChunk", id: 1 });
        if (blockedSourceTransfer || streamedCompileId) throw new Error("unrelated worker captured by compile cancellation gate");
      } finally {
        noise.terminate();
      }
      const pendingCompile = await BreraAsyncPoolTest.startAsyncRuntimeTask(
        streamedCompileRuntime,
        "ADD",
        [{ type: "int", value: 1n }],
      );
      for (let attempt = 0; attempt < 1_000 && !blockedSourceTransfer; attempt += 1) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      if (!blockedSourceTransfer) throw new Error("async streamed compile did not reach source transfer");
      pendingCompile.cancel();
      streamedCompileResult = await pendingCompile.result;
      for (let attempt = 0; attempt < 1_000 && !compileCancelId; attempt += 1) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      if (compileCancelId !== streamedCompileId) {
        throw new Error("async compile cancellation was not sent to the target worker");
      }
      const reusedSlot = await BreraAsyncPoolTest.startAsyncRuntimeTask(
        streamedCompileRuntime,
        "ADD",
        [{ type: "int", value: 1n }],
      );
      reusedSlotResult = await Promise.race([
        reusedSlot.result,
        new Promise((resolve) => setTimeout(() => resolve(null), 5_000)),
      ]);
      if (reusedSlotResult === null) reusedSlot.cancel();
    } finally {
      Worker.prototype.postMessage = streamedCompilePostMessage;
      await streamedCompileRuntime.dispose();
    }
    const output = {
      memorySyncs,
      memoryOutput: memoryOutputs.filter((op) => op.op === "text").map((op) => op.text).join(""),
      snapshotAdmissionError,
      ownership,
      partialResult,
      queuedStatus,
      queuedResult,
      gatedCancellation,
      add: await add.result,
      noisy: await noisy.result,
      missing: await missing.result,
      nested: await nested.result,
      input: await input.result,
      cancelled: await cancelled.result,
      directSnapshot: await directSnapshot.result,
      directSnapshotError,
      streamedCompileCancellation: {
        cancelled: streamedCompileResult,
        reused: reusedSlotResult,
      },
      asyncLoadType: asyncLoadRequests[0]?.type ?? "",
      asyncLoadSourceCount: asyncLoadRequests[0]?.type === "loadStreamed"
        ? asyncLoadRequests[0].bundle.sources.length
        : -1,
    };
    const postMessage = Worker.prototype.postMessage;
    const terminate = Worker.prototype.terminate;
    let heldRestore;
    let restoredWorker;
    let retiredRestoredWorker = false;
    let taskStartsAfterCancel = 0;
    Worker.prototype.terminate = function () {
      if (this === restoredWorker) retiredRestoredWorker = true;
      return terminate.call(this);
    };
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer) {
        const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
        if (request.type === "restore" && !heldRestore) {
          const worker = this;
          restoredWorker = worker;
          const onmessage = worker.onmessage;
          worker.onmessage = (event) => {
            if (event.data?.id !== message.id) {
              onmessage?.call(worker, event);
              return;
            }
            heldRestore = () => {
              worker.onmessage = onmessage;
              onmessage?.call(worker, event);
            };
          };
        } else if (heldRestore && request.type === "taskStartOwned") {
          taskStartsAfterCancel += 1;
        }
      }
      return postMessage.call(this, message, transfer);
    };
    try {
      const preStartCancelled = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "ADD", [
        { type: "int", value: 1n },
      ]);
      while (!heldRestore) await new Promise((resolve) => setTimeout(resolve, 0));
      preStartCancelled.cancel();
      heldRestore();
      await preStartCancelled.result;
      await new Promise((resolve) => setTimeout(resolve, 20));
      output.preStartCancel = { taskStarts: taskStartsAfterCancel, retired: retiredRestoredWorker };
    } finally {
      Worker.prototype.postMessage = postMessage;
      Worker.prototype.terminate = terminate;
    }

    let completedWorker;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer) {
        const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
        if (request.type === "taskStartOwned") completedWorker = this;
      }
      return postMessage.call(this, message, transfer);
    };
    try {
      const beforeFailure = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "ADD", [
        { type: "int", value: 3n },
      ]);
      await beforeFailure.result;
      completedWorker.onerror?.({ message: "forced idle worker failure" });
      const afterFailure = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "ADD", [
        { type: "int", value: 4n },
      ]);
      output.idleWorkerRecovery = await afterFailure.result;
    } finally {
      Worker.prototype.postMessage = postMessage;
    }
    runtime.dispose();

    const reloadEvents = [];
    const concurrency = Object.getOwnPropertyDescriptor(navigator, "hardwareConcurrency");
    Object.defineProperty(navigator, "hardwareConcurrency", { configurable: true, value: 4 });
    const reloadRuntime = BreraAsyncPoolTest.createRuntimeController({ onEvent: (event) => reloadEvents.push(event) });
    if (concurrency) Object.defineProperty(navigator, "hardwareConcurrency", concurrency);
    else delete navigator.hardwareConcurrency;
    const reloadBundle = (value) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/RELOAD-ASYNC.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          "#DIM MEM",
          'MEM = ASYNCMEM(1, "i32")',
          "INPUT",
          "ASYNCMEMFREE MEM",
          "INPUT",
          "RETURN",
          "@SPIN(ARG:0)",
          "#FUNCTION",
          "WHILE 1",
          "LOCAL = ASYNCMEMADD(ARG:0, 0, 1)",
          "WEND",
          "RETURNF 0",
          "@UNUSED()",
          "#FUNCTION",
          `RETURNF ${value}`,
        ].join("\n"),
      }],
    });
    let sharedBuffer;
    const heldCancel = [];
    let holdCancel = false;
    const reloadPostMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.type === "sharedMemorySync" && message.entries.length) {
        if (sharedBuffer && sharedBuffer !== message.entries[0].buffer) throw new Error("shared buffer changed");
        sharedBuffer = message.entries[0].buffer;
      }
      if (holdCancel && message?.packet instanceof ArrayBuffer &&
        BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request.type === "taskCancel") {
        const worker = this;
        heldCancel.push(() => reloadPostMessage.call(worker, message, transfer));
        return;
      }
      return reloadPostMessage.call(this, message, transfer);
    };
    const waitForReload = async (condition) => {
      const deadline = performance.now() + 10_000;
      while (!condition()) {
        if (performance.now() >= deadline) throw new Error("async reload condition timed out");
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
    };
    let reloadAsync;
    try {
      await reloadRuntime.load(reloadBundle(1));
      await reloadRuntime.start();
      await waitForReload(() => reloadEvents.at(-1)?.type === "needInput");
      const memory = await BreraAsyncPoolTest.evaluateRuntimeExpression(reloadRuntime, "MEM");
      const task = await BreraAsyncPoolTest.startAsyncRuntimeTask(reloadRuntime, "SPIN", [memory]);
      const otherTask = await BreraAsyncPoolTest.startAsyncRuntimeTask(reloadRuntime, "SPIN", [memory]);
      await waitForReload(() => sharedBuffer && Atomics.load(new Int32Array(sharedBuffer), 0) !== 0);
      await waitForReload(() => task.status === 1 && otherTask.status === 1);
      const view = new Int32Array(sharedBuffer);
      await globalThis.reloadWatchdog(true);
      const first = await BreraAsyncPoolTest.beginRuntimeReload(reloadRuntime);
      const parked = Atomics.load(view, 0);
      await new Promise((resolve) => setTimeout(resolve, 30));
      const parkedStable = Atomics.load(view, 0) === parked && task.status === 1 && otherTask.status === 1;
      await BreraAsyncPoolTest.hotReloadRuntime(reloadRuntime, reloadBundle(2));
      await BreraAsyncPoolTest.abortRuntimeReload(first);
      const deadline = performance.now() + 5_000;
      while (Atomics.load(view, 0) === parked && performance.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 0));
      const resumed = Atomics.load(view, 0) !== parked && task.status === 1 && otherTask.status === 1;
      const second = await BreraAsyncPoolTest.beginRuntimeReload(reloadRuntime);
      await BreraAsyncPoolTest.hotReloadRuntime(reloadRuntime, reloadBundle(2));
      holdCancel = true;
      const finalized = BreraAsyncPoolTest.finalizeRuntimeReload(second);
      await waitForReload(() => heldCancel.length === 2);
      const early = await Promise.race([finalized.then(() => true), new Promise((resolve) => setTimeout(() => resolve(false), 30))]);
      const pendingStatus = task.status;
      heldCancel.forEach((release) => release());
      await finalized;
      const result = await Promise.all([task.result, otherTask.result]);
      await globalThis.reloadWatchdog(false);
      Atomics.store(view, 0, 7);
      await new Promise((resolve) => setTimeout(resolve, 30));
      const afterCancel = Atomics.load(view, 0);
      let snapshotError = "";
      try { await BreraAsyncPoolTest.snapshotRuntime(reloadRuntime); } catch (error) { snapshotError = error.message; }
      await reloadRuntime.submitInput("0");
      await waitForReload(() => reloadEvents.filter(({ type }) => type === "needInput").length >= 2);
      const snapshot = await BreraAsyncPoolTest.snapshotRuntime(reloadRuntime);
      reloadAsync = { parkedStable, resumed, early, pendingStatus, result, afterCancel, snapshotError, snapshotBytes: snapshot.byteLength };
    } finally {
      Worker.prototype.postMessage = reloadPostMessage;
      await reloadRuntime.dispose();
    }
    output.reloadAsync = reloadAsync;

    const workerFailureRuntime = BreraAsyncPoolTest.createRuntimeController();
    await workerFailureRuntime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/WORKER_CONSTRUCTION.ERB",
        layer: 0,
        text: "@SYSTEM_TITLE\nINPUT\nRETURN\n@ORPHAN()\n#FUNCTION\nRETURNF 1\n@EXPECTED()\n#FUNCTION\nRETURNF 2\n",
      }],
    });
    await workerFailureRuntime.start();
    const NativeWorker = globalThis.Worker;
    let failConstruction = true;
    globalThis.Worker = class extends NativeWorker {
      constructor(...arguments_) {
        if (failConstruction) {
          failConstruction = false;
          throw new DOMException("forced task worker construction failure", "SecurityError");
        }
        super(...arguments_);
      }
    };
    let constructionError = "";
    try {
      const failed = await BreraAsyncPoolTest.startAsyncRuntimeTask(
        workerFailureRuntime,
        "ORPHAN",
      );
      await failed.result;
    } catch (error) {
      constructionError = error instanceof Error ? error.message : String(error);
    } finally {
      globalThis.Worker = NativeWorker;
    }
    const startedFunctions = [];
    const constructionPostMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer) {
        const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
        if (request.type === "taskStartOwned") startedFunctions.push(request.function);
      }
      return constructionPostMessage.call(this, message, transfer);
    };
    try {
      const expected = await BreraAsyncPoolTest.startAsyncRuntimeTask(
        workerFailureRuntime,
        "EXPECTED",
      );
      output.workerConstruction = {
        error: constructionError,
        result: await expected.result,
        startedFunctions,
      };
    } finally {
      Worker.prototype.postMessage = constructionPostMessage;
      await workerFailureRuntime.dispose();
    }

    const lifecycleBundle = {
      profile: "emuEe",
      sources: [{
        path: "ERB/DIRECT-RACE.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          "RETURN",
          "@SPIN()",
          "#FUNCTION",
          "WHILE 1",
          "WEND",
          "RETURNF 0",
        ].join("\n"),
      }],
    };
    const raceDirectStart = async (transition) => {
      const raceRuntime = BreraAsyncPoolTest.createRuntimeController();
      const loadRequests = [];
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "loadStreamed") loadRequests.push(request);
        }
        return postMessage.call(this, message, transfer);
      };
      try {
        await raceRuntime.load(lifecycleBundle);
        const snapshot = await BreraAsyncPoolTest.snapshotRuntime(raceRuntime);
        const pending = BreraAsyncPoolTest.startAsyncRuntimeTask(raceRuntime, "SPIN");
        const transitioned = transition(raceRuntime, snapshot);
        const task = await pending;
        await transitioned;
        const terminal = await Promise.race([
          task.result,
          new Promise((resolve) => setTimeout(() => resolve(null), 100)),
        ]);
        if (!terminal) task.cancel();
        const result = terminal ?? await task.result;
        raceRuntime.dispose();
        return {
          state: terminal ? result.state : "pending",
          loadRequests: loadRequests.length,
        };
      } finally {
        Worker.prototype.postMessage = postMessage;
      }
    };
    output.lifecycleRaces = {
      restore: await raceDirectStart((raceRuntime, snapshot) =>
        BreraAsyncPoolTest.restoreRuntime(raceRuntime, snapshot)),
      load: await raceDirectStart((raceRuntime) => raceRuntime.load(lifecycleBundle)),
      stop: await raceDirectStart((raceRuntime) => raceRuntime.stop()),
    };

    const snapshotEvents = [];
    let resolveSnapshotHalt;
    const snapshotHalted = new Promise((resolve) => {
      resolveSnapshotHalt = resolve;
    });
    const snapshotRuntime = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        snapshotEvents.push(event);
        if (event.type === "halt" || event.type === "fault") resolveSnapshotHalt();
      },
    });
    await snapshotRuntime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/SNAPSHOT.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          'LOCAL = ASYNC("SPIN")',
          "INPUT",
          "PRINTVL ASYNCSTATUS(LOCAL)",
          "PRINTVL ASYNCCANCEL(LOCAL)",
          "RETURN",
          "@SPIN()",
          "#FUNCTION",
          "WHILE 1",
          "WEND",
          "RETURNF 0",
        ].join("\n"),
      }],
    });
    await snapshotRuntime.start();
    while (snapshotEvents.at(-1)?.type !== "needInput") {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    let snapshotError = "";
    try {
      await BreraAsyncPoolTest.snapshotRuntime(snapshotRuntime);
    } catch (error) {
      snapshotError = error.message;
    }
    await snapshotRuntime.submitInput("0");
    await snapshotHalted;
    snapshotRuntime.dispose();
    output.snapshot = {
      error: snapshotError,
      output: snapshotEvents
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
    };

    let resolveCompletedTaskInput;
    const completedTaskInput = new Promise((resolve) => {
      resolveCompletedTaskInput = resolve;
    });
    const completedTaskRuntime = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        if (event.type === "needInput") resolveCompletedTaskInput();
      },
    });
    await completedTaskRuntime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/COMPLETED-TASK.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          'LOCAL = ASYNC("DONE")',
          "ASYNCWAIT LOCAL",
          "LOCAL:2 = 65536",
          "INPUT",
          "RETURN",
          "@DONE()",
          "#FUNCTION",
          "RETURNF 42",
        ].join("\n"),
      }],
    });
    void completedTaskRuntime.start();
    await completedTaskInput;
    let completedTaskSnapshotError = "";
    try {
      await BreraAsyncPoolTest.snapshotRuntime(completedTaskRuntime);
    } catch (error) {
      completedTaskSnapshotError = error.message;
    }
    completedTaskRuntime.dispose();
    output.completedTaskSnapshotError = completedTaskSnapshotError;

    const sharedSnapshotRuntime = BreraAsyncPoolTest.createRuntimeController({
      onEvent() {},
    });
    await sharedSnapshotRuntime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/SHARED-SNAPSHOT.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          'LOCAL = ASYNCMEM(1, "i32")',
          "INPUT",
          "RETURN",
        ].join("\n"),
      }],
    });
    await sharedSnapshotRuntime.start();
    let sharedSnapshotError = "";
    try {
      await BreraAsyncPoolTest.snapshotRuntime(sharedSnapshotRuntime);
    } catch (error) {
      sharedSnapshotError = error.message;
    }
    sharedSnapshotRuntime.dispose();
    output.sharedSnapshot = { error: sharedSnapshotError };

    const cancelledHandleBundle = (message) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/CANCELLED-HANDLE.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          'LOCAL = ASYNC("SPIN")',
          "INPUT",
          "PRINTVL ASYNCSTATUS(LOCAL)",
          "PRINTVL ASYNCREADY(LOCAL)",
          "PRINTVL ASYNCCANCEL(LOCAL)",
          "PRINTVL ASYNCWAIT(LOCAL)",
          "PRINTVL RESULT:1",
          "PRINTVL RESULT:2",
          "PRINTSL ASYNCERROR(LOCAL)",
          "PRINTVL ASYNCCANCEL(LOCAL)",
          `PRINTL ${message}`,
          "RETURN",
          "@SPIN()",
          "#FUNCTION",
          "WHILE 1",
          "WEND",
          "RETURNF 0",
        ].join("\n"),
      }],
    });
    const cancelledHandleOutput = (events) => events
      .filter(({ type }) => type === "outputBatch")
      .flatMap(({ ops }) => ops)
      .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
      .join("");
    const runCancelledHandleTransition = async (kind) => {
      const events = [];
      let resolveHalt;
      const halted = new Promise((resolve) => { resolveHalt = resolve; });
      const runtime = BreraAsyncPoolTest.createRuntimeController({
        onEvent(event) {
          events.push(event);
          if (event.type === "halt" || event.type === "fault") resolveHalt();
        },
      });
      await runtime.load(cancelledHandleBundle("old"));
      await runtime.start();
      while (!events.some(({ type }) => type === "needInput")) {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      if (kind === "quickSave") {
        try {
          await BreraAsyncPoolTest.snapshotRuntimeForQuickSave(runtime);
        } catch (error) {
          events.push({ type: "quickError", message: error.message });
        }
      } else if (kind === "quickLoad") {
        try {
          const snapshot = await BreraAsyncPoolTest.snapshotRuntimeForQuickSave(runtime);
          await BreraAsyncPoolTest.restoreRuntime(runtime, snapshot);
        } catch (error) {
          events.push({ type: "quickError", message: error.message });
        }
      } else {
        await BreraAsyncPoolTest.hotReloadRuntime(runtime, cancelledHandleBundle("reloaded"));
      }
      await runtime.submitInput("0");
      await halted;
      const result = {
        output: cancelledHandleOutput(events),
        terminal: events.at(-1)?.type,
        error: events.find(({ type }) => type === "quickError")?.message ?? "",
      };
      runtime.dispose();
      return result;
    };
    output.cancelledHandles = {
      quickSave: await runCancelledHandleTransition("quickSave"),
      quickLoad: await runCancelledHandleTransition("quickLoad"),
      hotReload: await runCancelledHandleTransition("hotReload"),
    };

    const failedTaskBundle = {
      profile: "emuEe",
      sources: [{
        path: "ERB/FAILED-TASK.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          'LOCAL = ASYNC("DONE")',
          "PRINTVL ASYNCSTATUS(LOCAL)",
          "PRINTVL ASYNCREADY(LOCAL)",
          "PRINTVL ASYNCWAIT(LOCAL)",
          "PRINTSL ASYNCERROR(LOCAL)",
          "INPUT",
          "PRINTVL ASYNCSTATUS(LOCAL)",
          "PRINTVL ASYNCREADY(LOCAL)",
          "PRINTVL ASYNCWAIT(LOCAL)",
          "PRINTSL ASYNCERROR(LOCAL)",
          "RETURN",
          "@DONE()",
          "#FUNCTION",
          "RETURNF 42",
        ].join("\n"),
      }],
    };
    const failedEvents = [];
    let resolveFailedInput;
    const failedInput = new Promise((resolve) => { resolveFailedInput = resolve; });
    const failedRuntime = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        failedEvents.push(event);
        if (event.type === "needInput") resolveFailedInput();
      },
    });
    await failedRuntime.load(failedTaskBundle);
    const originalWorker = globalThis.Worker;
    globalThis.Worker = class extends originalWorker {
      constructor() { throw new Error("forced task worker construction failure"); }
    };
    try {
      await failedRuntime.start();
      await failedInput;
    } finally {
      globalThis.Worker = originalWorker;
    }
    const failedSnapshot = await BreraAsyncPoolTest.snapshotRuntime(failedRuntime);
    failedRuntime.dispose();

    const restoredFailedEvents = [];
    let resolveFailedHalt;
    const failedHalt = new Promise((resolve) => { resolveFailedHalt = resolve; });
    const restoredFailedRuntime = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        restoredFailedEvents.push(event);
        if (event.type === "halt" || event.type === "fault") resolveFailedHalt();
      },
    });
    await restoredFailedRuntime.load(failedTaskBundle);
    await BreraAsyncPoolTest.restoreRuntime(restoredFailedRuntime, failedSnapshot);
    await restoredFailedRuntime.submitInput("0");
    await failedHalt;
    output.failedTask = {
      before: cancelledHandleOutput(failedEvents),
      after: cancelledHandleOutput(restoredFailedEvents),
      terminal: restoredFailedEvents.at(-1)?.type,
    };
    restoredFailedRuntime.dispose();

    const unstableQuickRuntime = BreraAsyncPoolTest.createRuntimeController();
    await unstableQuickRuntime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/UNSTABLE-QUICK.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          "WHILE 1",
          'LOCAL = ASYNC("SPIN")',
          "WEND",
          "@SPIN()",
          "#FUNCTION",
          "WHILE 1",
          "WEND",
          "RETURNF 0",
        ].join("\n"),
      }],
    });
    void unstableQuickRuntime.start();
    while (BreraAsyncPoolTest.runtimeState(unstableQuickRuntime) !== "waitingHost") {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    let unstableQuickError = "";
    try {
      await BreraAsyncPoolTest.snapshotRuntimeForQuickSave(unstableQuickRuntime);
    } catch (error) {
      unstableQuickError = error instanceof Error ? error.message : String(error);
    }
    output.unstableQuick = {
      error: unstableQuickError,
      state: BreraAsyncPoolTest.runtimeState(unstableQuickRuntime),
    };
    unstableQuickRuntime.dispose();

    const persistedAsyncBundle = {
      profile: "emuEe",
      sources: [{
        path: "ERB/PERSISTED-ASYNC.ERB",
        layer: 0,
        text: [
          "@SYSTEM_TITLE",
          'LOCAL = ASYNC("DONE")',
          "ASYNCWAIT LOCAL",
          'LOCAL:1 = ASYNC("SPIN")',
          "ASYNCCANCEL LOCAL:1",
          "ASYNCWAIT LOCAL:1",
          "INPUT",
          "PRINTVL ASYNCSTATUS(LOCAL)",
          "PRINTVL ASYNCWAIT(LOCAL)",
          "PRINTVL RESULT:1",
          "PRINTVL RESULT:2",
          "PRINTVL ASYNCSTATUS(LOCAL:1)",
          "PRINTVL ASYNCCANCEL(LOCAL:1)",
          'LOCAL:2 = ASYNC("DONE")',
          "PRINTVL LOCAL:2",
          "PRINTVL ASYNCWAIT(LOCAL:2)",
          "PRINTVL RESULT:1",
          "PRINTVL RESULT:2",
          "RETURN",
          "@DONE()",
          "#FUNCTION",
          "RETURNF 42",
          "@SPIN()",
          "#FUNCTION",
          "WHILE 1",
          "WEND",
          "RETURNF 0",
        ].join("\n"),
      }],
    };
    const persistedEvents = [];
    let resolvePersistedInput;
    const persistedInput = new Promise((resolve) => { resolvePersistedInput = resolve; });
    const persisted = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        persistedEvents.push(event);
        if (event.type === "needInput") resolvePersistedInput();
      },
    });
    await persisted.load(persistedAsyncBundle);
    void persisted.start();
    await persistedInput;
    const persistedSnapshot = await BreraAsyncPoolTest.snapshotRuntimeForQuickSave(persisted);
    persisted.dispose();

    const restoredEvents = [];
    let resolveRestoredHalt;
    const restoredHalt = new Promise((resolve) => { resolveRestoredHalt = resolve; });
    const restored = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        restoredEvents.push(event);
        if (event.type === "halt" || event.type === "fault") resolveRestoredHalt();
      },
    });
    await restored.load(persistedAsyncBundle);
    await BreraAsyncPoolTest.restoreRuntime(restored, persistedSnapshot);
    await restored.submitInput("0");
    await restoredHalt;
    output.persistedAsync = {
      output: cancelledHandleOutput(restoredEvents),
      terminal: restoredEvents.at(-1)?.type,
    };
    restored.dispose();

    const stateByteEnvelope = BreraAsyncPoolTest.decodePacket(persistedSnapshot);
    const oversizedState = "x".repeat(5 * 1024 * 1024);
    const oversizedAsyncSnapshot = BreraAsyncPoolTest.encodePacket({
      kind: "brera-runtime-snapshot",
      timePoint: 1n,
      version: 1,
      runtime: stateByteEnvelope.runtime,
      inputTimeoutRemaining: null,
      async: {
        nextHandle: 3,
        tasks: [
          { handle: 1, status: 2, value: { type: "string", value: oversizedState }, error: null },
          { handle: 2, status: 2, value: { type: "string", value: oversizedState }, error: null },
        ],
      },
    });
    const oversizedRuntime = BreraAsyncPoolTest.createRuntimeController();
    await oversizedRuntime.load(persistedAsyncBundle);
    let oversizedStateError = "";
    try {
      await BreraAsyncPoolTest.restoreRuntime(oversizedRuntime, oversizedAsyncSnapshot);
    } catch (error) {
      oversizedStateError = error instanceof Error ? error.message : String(error);
    }
    oversizedRuntime.dispose();
    output.oversizedAsyncState = oversizedStateError;

    const malformedRestoreRuntime = BreraAsyncPoolTest.createRuntimeController();
    await malformedRestoreRuntime.load(lifecycleBundle);
    const survivingTask = await BreraAsyncPoolTest.startAsyncRuntimeTask(
      malformedRestoreRuntime,
      "SPIN",
    );
    const malformedEnvelope = BreraAsyncPoolTest.encodePacket({
      kind: "brera-runtime-snapshot",
      timePoint: 1n,
      version: 99,
      runtime: stateByteEnvelope.runtime,
      async: { nextHandle: 1, tasks: [] },
    });
    let malformedRestoreError = "";
    try {
      await BreraAsyncPoolTest.restoreRuntime(malformedRestoreRuntime, malformedEnvelope);
    } catch (error) {
      malformedRestoreError = error instanceof Error ? error.message : String(error);
    }
    const excessiveTimeoutEnvelope = BreraAsyncPoolTest.encodePacket({
      kind: "brera-runtime-snapshot",
      timePoint: 1n,
      version: 1,
      runtime: stateByteEnvelope.runtime,
      inputTimeoutRemaining: 1e300,
      async: { nextHandle: 1, tasks: [] },
    });
    let excessiveTimeoutError = "";
    try {
      await BreraAsyncPoolTest.restoreRuntime(
        malformedRestoreRuntime,
        excessiveTimeoutEnvelope,
      );
    } catch (error) {
      excessiveTimeoutError = error instanceof Error ? error.message : String(error);
    }
    const prematureTaskResult = await Promise.race([
      survivingTask.result,
      new Promise((resolve) => setTimeout(() => resolve(null), 50)),
    ]);
    survivingTask.cancel();
    await survivingTask.result;
    await malformedRestoreRuntime.dispose();
    output.malformedRestore = {
      error: malformedRestoreError,
      excessiveTimeoutError,
      prematureTaskResult,
    };

    const events = [];
    let resolveHalt;
    const halted = new Promise((resolve) => {
      resolveHalt = resolve;
    });
    const integrated = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        events.push(event);
        if (event.type === "halt" || event.type === "fault") resolveHalt();
      },
    });
    await integrated.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/ASYNC-INTEGRATED.ERB",
          layer: 0,
          text: [
            "@SYSTEM_TITLE",
            "MONEY = 40",
            'LOCAL = ASYNC("SPIN")',
            "PRINTVL ASYNCSTATUS(LOCAL)",
            "PRINTVL ASYNCREADY(LOCAL)",
            "PRINTVL ASYNCWAIT(LOCAL, 0)",
            "PRINTVL RESULT:1",
            "PRINTVL RESULT:2",
            "PRINTVL ASYNCCANCEL(LOCAL)",
            "PRINTVL ASYNCWAIT(LOCAL)",
            "PRINTVL RESULT:1",
            "PRINTVL RESULT:2",
            "PRINTVL ASYNCREADY(LOCAL)",
            "PRINTVL ASYNCCANCEL(LOCAL)",
            'LOCAL = ASYNC(\"ADD\", 2)',
            "PRINTVL ASYNCWAIT(LOCAL)",
            "PRINTVL RESULT:1",
            "PRINTVL RESULT:2",
            'LOCAL = ASYNC("TEXT")',
            "PRINTSL ASYNCWAITS(LOCAL)",
            "PRINTVL RESULT:1",
            "PRINTVL RESULT:2",
            'ASYNCSTART "ADD", 42',
            "PRINTVL ASYNCWAIT(RESULT)",
            "PRINTVL ASYNCMEMAVAILABLE()",
            'LOCAL = ASYNCMEM(4, "i32")',
            "PRINTVL ASYNCMEMSET(LOCAL, 0, 40)",
            'LOCAL:1 = ASYNC("SHARED_ADD", LOCAL)',
            "PRINTVL ASYNCWAIT(LOCAL:1)",
            "PRINTVL ASYNCMEMGET(LOCAL, 0)",
            "PRINTVL ASYNCMEMCAS(LOCAL, 0, 42, 7)",
            "PRINTVL ASYNCRAWGET(LOCAL, 0)",
            "ASYNCMEMFREE LOCAL",
            'LOCAL = ASYNC(\"NOISY\")',
            "PRINTVL ASYNCWAIT(LOCAL)",
            "PRINTVL RESULT:2",
            "PRINTSL ASYNCERROR(LOCAL)",
            "RETURN",
            "@ADD(ARG:0)",
            "#FUNCTION",
            "RETURNF MONEY + ARG:0",
            "@TEXT()",
            "#FUNCTIONS",
            'RETURNF "done"',
            "@SPIN()",
            "#FUNCTION",
            "WHILE 1",
            "WEND",
            "RETURNF 0",
            "@SHARED_ADD(ARG:0)",
            "#FUNCTION",
            "RETURNF ASYNCMEMADD(ARG:0, 0, 2)",
            "@NOISY()",
            "#FUNCTION",
            "PRINTL forbidden",
            "RETURNF 0",
          ].join("\n"),
        },
      ],
    });
    await integrated.start();
    await halted;
    integrated.dispose();
    return {
      ...output,
      integrated: events
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      terminal: events.at(-1)?.type,
    };
  }), reloadTimeout]).finally(() => clearTimeout(reloadTimer)).catch((error) => {
    throw new Error(`${error.message}\n${browserErrors.join("\n")}`);
  });
  assert.deepEqual(result.add, {
    state: "complete",
    value: { type: "int", value: 42 },
  });
  assert.match(result.snapshotAdmissionError, /async task snapshot byte limit/);
  assert.deepEqual(result.ownership, { transferred: 0, alias: 0, partialBuffer: 3 });
  assert.deepEqual(result.partialResult, { state: "cancelled" });
  assert.deepEqual(result.memorySyncs, [0, 2, 0, 1, 0]);
  assert.equal(result.memoryOutput, "MEMORY=34");
  assert.equal(result.queuedStatus, 0);
  assert.deepEqual(result.queuedResult, { state: "cancelled" });
  assert.deepEqual(result.gatedCancellation, { runningStatus: 1, early: null, result: { state: "cancelled" } });
  assert.equal(result.noisy.state, "fault");
  assert.equal(result.noisy.fault.code, "E_ASYNC_OUTPUT");
  assert.equal(result.noisy.fault.span.source, 0);
  assert.ok(result.noisy.fault.span.line > 0);
  assert.equal(result.missing.state, "fault");
  assert.equal(result.missing.fault.code, "E_ASYNC_FUNCTION");
  assert.equal(result.nested.state, "fault");
  assert.equal(result.nested.fault.code, "E_ASYNC_HOST");
  assert.equal(result.input.state, "fault");
  assert.equal(result.input.fault.code, "E_ASYNC_INPUT");
  assert.deepEqual(result.cancelled, { state: "cancelled" });
  assert.deepEqual(result.directSnapshot, { state: "cancelled" });
  assert.deepEqual(result.preStartCancel, { taskStarts: 0, retired: true });
  assert.equal(result.reloadAsync.parkedStable, true);
  assert.equal(result.reloadAsync.resumed, true);
  assert.equal(result.reloadAsync.early, false);
  assert.equal(result.reloadAsync.pendingStatus, 1);
  assert.deepEqual(result.reloadAsync.result, [{ state: "cancelled" }, { state: "cancelled" }]);
  assert.equal(result.reloadAsync.afterCancel, 7);
  assert.match(result.reloadAsync.snapshotError, /cannot preserve shared memory handles/);
  assert.ok(result.reloadAsync.snapshotBytes > 0);
  assert.deepEqual(result.idleWorkerRecovery, {
    state: "complete",
    value: { type: "int", value: 44 },
  });
  assert.match(result.workerConstruction.error, /forced task worker construction failure/);
  assert.deepEqual(result.workerConstruction.result, {
    state: "complete",
    value: { type: "int", value: 2 },
  });
  assert.deepEqual(result.workerConstruction.startedFunctions, ["EXPECTED"]);
  assert.ok(["loadStreamed", "loadArtifact"].includes(result.asyncLoadType));
  if (result.asyncLoadType === "loadStreamed") assert.equal(result.asyncLoadSourceCount, 0);
  assert.match(result.directSnapshotError, /cannot preserve async task handles/);
  assert.deepEqual(result.streamedCompileCancellation, {
    cancelled: { state: "cancelled" },
    reused: { state: "complete", value: { type: "int", value: 1 } },
  });
  assert.deepEqual(result.lifecycleRaces, {
    restore: { state: "cancelled", loadRequests: 1 },
    load: { state: "cancelled", loadRequests: 2 },
    stop: { state: "cancelled", loadRequests: 1 },
  });
  assert.match(result.snapshot.error, /cannot preserve async task handles/);
  assert.match(result.snapshot.output, /^[01]\n1\n$/);
  assert.equal(result.completedTaskSnapshotError, "");
  assert.match(result.sharedSnapshot.error, /cannot preserve shared memory handles/);
  for (const kind of ["quickSave", "quickLoad"]) {
    assert.match(result.cancelledHandles[kind].output, /^[01]\n/);
    result.cancelledHandles[kind].output = result.cancelledHandles[kind].output.replace(/^[01]\n/, "1\n");
  }
  assert.deepEqual(result.cancelledHandles, {
    quickSave: {
      output: "1\n0\n1\n0\n0\n4\n\n0\nold\n",
      terminal: "halt",
      error: "runtime snapshots cannot preserve async task handles",
    },
    quickLoad: {
      output: "1\n0\n1\n0\n0\n4\n\n0\nold\n",
      terminal: "halt",
      error: "runtime snapshots cannot preserve async task handles",
    },
    hotReload: {
      output: "4\n1\n0\n0\n0\n4\n\n0\nreloaded\n",
      terminal: "halt",
      error: "",
    },
  });
  assert.deepEqual(result.failedTask, {
    before: "3\n1\n0\nforced task worker construction failure\n",
    after: "3\n1\n0\nforced task worker construction failure\n",
    terminal: "halt",
  });
  assert.deepEqual(result.unstableQuick, {
    error: "quick snapshot requires a stable runtime, got waitingHost",
    state: "waitingHost",
  });
  assert.deepEqual(result.persistedAsync, {
    output: "2\n42\n0\n2\n4\n0\n3\n42\n0\n2\n",
    terminal: "halt",
  });
  assert.equal(result.oversizedAsyncState, "invalid runtime snapshot envelope");
  assert.deepEqual(result.malformedRestore, {
    error: "invalid runtime snapshot envelope",
    excessiveTimeoutError: "invalid runtime snapshot envelope",
    prematureTaskResult: null,
  });
  assert.match(result.integrated, /^[01]\n0\n0\n1\n[01]\n/);
  assert.equal(
    result.integrated.replace(/^[01]\n0\n0\n1\n[01]\n/, "1\n0\n0\n1\n1\n"),
    "1\n0\n0\n1\n1\n1\n0\n0\n4\n1\n0\n42\n0\n2\ndone\n0\n2\n82\n1\n40\n42\n42\n42\n7\n0\n3\n[E_ASYNC_OUTPUT] async tasks cannot write console output\n",
  );
  assert.equal(result.terminal, "halt");

  for (const forceMismatch of [false, true]) {
    const memoryDeltas = await page.evaluate(async (forceMismatch) => {
      let inputCount = 0;
      const firstInput = Promise.withResolvers();
      const secondInput = Promise.withResolvers();
      const output = [];
      const memoryRuntime = BreraAsyncPoolTest.createRuntimeController({
        onEvent(event) {
          if (event.type === "outputBatch") output.push(...event.ops);
          if (event.type === "needInput") {
            inputCount += 1;
            if (inputCount === 1) firstInput.resolve();
            else secondInput.resolve();
          }
          if (event.type === "fault") secondInput.reject(new Error(event.fault.message));
        },
      });
      const original = Worker.prototype.postMessage;
      const messages = [];
      let measure = false;
      let mismatched = false;
      Worker.prototype.postMessage = function (message, transfer) {
        if (measure && (message?.type === "sharedMemorySync" || message?.type === "sharedMemoryChange")) messages.push(message);
        if (measure && forceMismatch && !mismatched && message?.type === "sharedMemoryChange") {
          mismatched = true;
          message = { ...message, change: { ...message.change, previousRevision: -1 } };
        }
        return original.call(this, message, transfer);
      };
      try {
        await memoryRuntime.load({ profile: "emuEe", sources: [{ path: "DELTAS.ERB", layer: 0, text: [
          "@SYSTEM_TITLE", 'LOCAL:2 = ASYNCMEM(2, "i32")', 'LOCAL:4 = ASYNCMEM(1, "i32")', 'LOCAL:1 = ASYNC("WATCH", LOCAL:2)',
          "WHILE ASYNCSTATUS(LOCAL:1) != 1", "WEND", "INPUT",
          "REPEAT 128", 'LOCAL = ASYNCMEM(1, "i32")', "REND", "ASYNCMEMFREE LOCAL:4",
          "LOCAL:3 = ASYNCMEMSET(LOCAL, 0, 42)", "LOCAL:3 = ASYNCMEMSET(LOCAL:2, 1, LOCAL)",
          "LOCAL:3 = ASYNCMEMSET(LOCAL:2, 0, 1)", "ASYNCWAIT LOCAL:1", "PRINTFORML RESULT={RESULT}", "INPUT", "RETURN",
          "@WATCH(ARG)", "#FUNCTION", "WHILE ASYNCMEMGET(ARG, 0) == 0", "WEND",
          "RETURNF ASYNCMEMGET(ASYNCMEMGET(ARG, 1), 0)",
        ].join("\n") }] });
        await memoryRuntime.start();
        await firstInput.promise;
        measure = true;
        await memoryRuntime.submitInput("0");
        await secondInput.promise;
        return {
          added: messages.filter(({ type, change }) => type === "sharedMemoryChange" && "add" in change).length,
          removed: messages.filter(({ type, change }) => type === "sharedMemoryChange" && "remove" in change).length,
          full: messages.filter(({ type }) => type === "sharedMemorySync").length,
          output: output.filter(({ op }) => op === "text").map(({ text }) => text).join(""),
        };
      } finally {
        Worker.prototype.postMessage = original;
        await memoryRuntime.dispose();
      }
    }, forceMismatch);
    assert.deepEqual(memoryDeltas, { added: 128, removed: 1, full: Number(forceMismatch), output: "RESULT=42" });
  }

  const slowCompile = await page.evaluate(async () => {
    const firstInput = Promise.withResolvers();
    const secondInput = Promise.withResolvers();
    let inputCount = 0;
    const runtime = BreraAsyncPoolTest.createRuntimeController({
      onEvent(event) {
        if (event.type === "needInput") {
          inputCount += 1;
          if (inputCount === 1) firstInput.resolve();
          else secondInput.resolve();
        }
        if (event.type === "fault") secondInput.reject(new Error(event.fault.message));
      },
    });
    const bundle = (value) => ({ profile: "emuEe", sources: [{ path: "SLOW.ERB", layer: 0, text: [
      "@SYSTEM_TITLE", "INPUT", 'LOCAL = ASYNCMEM(1, "i32")', "INPUT", "RETURN",
      "@VALUE()", "#FUNCTION", `RETURNF ${value}`,
    ].join("\n") }] });
    await runtime.load(bundle(41));
    await runtime.load(bundle(42));
    await runtime.start();
    await firstInput.promise;
    const original = Worker.prototype.postMessage;
    const held = Promise.withResolvers();
    let target = null;
    let requestId = 0;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.compileSourceCount === 1) {
        const request = BreraAsyncPoolTest.decodePacket(new Uint8Array(message.packet)).request;
        if (request.sources?.[0]?.path === "SLOW.ERB") { target = this; requestId = message.id; }
      }
      if (this === target && message?.id === requestId && (message.type === "compileSourceChunk" || message.type === "compileSourceBatch")) {
        target = null;
        const worker = this;
        setTimeout(() => original.call(worker, message, transfer), 6_000);
        held.resolve();
        return;
      }
      return original.call(this, message, transfer);
    };
    try {
      const task = await BreraAsyncPoolTest.startAsyncRuntimeTask(runtime, "VALUE");
      await held.promise;
      await runtime.submitInput("0");
      await secondInput.promise;
      return await task.result;
    } finally {
      Worker.prototype.postMessage = original;
      await runtime.dispose();
    }
  });
  assert.deepEqual(slowCompile, { state: "complete", value: { type: "int", value: 42 } });
} finally {
  await browser.close();
  await new Promise((resolve, reject) =>
    server.close((error) => (error ? reject(error) : resolve())),
  );
}

console.log("adaptive async pool ok");
