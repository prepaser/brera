import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const script = "build/runtime/hot-reload-test.js";
await build({
  stdin: {
    contents:
      'export { canDeferCompileArtifact, createRuntimeController, evaluateRuntimeExpression, hotReloadRuntime, invalidateRuntimeHostVariables, restoreRuntime, RuntimeReloadError, snapshotRuntime, startAsyncRuntimeTask, submitPrimitiveInput, runtimeState, syncRuntimeHostVariables } from "./web/runtime/controller.ts"; export { decodePacket } from "./web/runtime/protocol.ts";',
    resolveDir: process.cwd(),
    sourcefile: "runtime-hot-reload-entry.ts",
  },
  outfile: script,
  bundle: true,
  format: "iife",
  globalName: "BreraHotReloadTest",
  platform: "browser",
  target: "chrome120",
  define: { __BRERA_CORE_HASH__: '"hot-reload-test"' },
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ path: script });
  assert.deepEqual(await page.evaluate(() => ({
    highSourceBytes: BreraHotReloadTest.canDeferCompileArtifact({
      sourceBytes: 59 * 1024 * 1024,
      instructionCount: 1_176_120,
    }),
    highInstructionCount: BreraHotReloadTest.canDeferCompileArtifact({
      sourceBytes: Math.floor(53.4 * 1024 * 1024),
      instructionCount: 1_331_013,
    }),
    oversized: BreraHotReloadTest.canDeferCompileArtifact({
      sourceBytes: 512 * 1024 * 1024,
      instructionCount: 1,
    }),
  })), { highSourceBytes: true, highInstructionCount: true, oversized: false });
  const deferredCache = await page.evaluate(async () => {
    await new Promise((resolve, reject) => {
      const request = indexedDB.deleteDatabase("brera-compile-artifacts");
      request.onsuccess = () => resolve();
      request.onerror = () => reject(request.error);
    });
    const loadReports = [];
    const runtime = BreraHotReloadTest.createRuntimeController({
      onLoadReport: (report) => loadReports.push(report),
    });
    await runtime.load({
      profile: "emuEe",
      sources: [
        {
          path: "ERB/DEFERRED_CACHE.ERB",
          layer: 0,
          text: "@SYSTEM_TITLE\nINPUT\nRETURN\n",
        },
      ],
    });
    await runtime.start();
    if (loadReports.length !== 1 || loadReports[0].cacheHit || loadReports[0].stats.sourceCount !== 1 || loadReports[0].elapsedMs < 0) {
      throw new Error(`invalid initial load report: ${JSON.stringify(loadReports)}`);
    }
    await new Promise((resolve) => setTimeout(resolve, 1_250));
    const count = await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-compile-artifacts");
      request.onsuccess = () => {
        const countRequest = request.result
          .transaction("programs")
          .objectStore("programs")
          .count();
        countRequest.onsuccess = () => resolve(countRequest.result);
        countRequest.onerror = () => reject(countRequest.error);
      };
      request.onerror = () => reject(request.error);
    });
    runtime.dispose();
    const requests = [];
    const postMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer) {
        requests.push(
          BreraHotReloadTest.decodePacket(new Uint8Array(message.packet)).request.type,
        );
      }
      return postMessage.call(this, message, transfer);
    };
    try {
      const cachedReports = [];
      const cachedRuntime = BreraHotReloadTest.createRuntimeController({
        onLoadReport: (report) => cachedReports.push(report),
      });
      await cachedRuntime.load({
        profile: "emuEe",
        sources: [
          {
            path: "ERB/DEFERRED_CACHE.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nINPUT\nRETURN\n",
          },
        ],
      });
      if (cachedReports.length !== 1 || !cachedReports[0].cacheHit || cachedReports[0].stats.sourceCount !== 1) {
        throw new Error(`invalid cached load report: ${JSON.stringify(cachedReports)}`);
      }
      cachedRuntime.dispose();
    } finally {
      Worker.prototype.postMessage = postMessage;
    }
    await new Promise((resolve, reject) => {
      const request = indexedDB.open("brera-compile-artifacts");
      request.onsuccess = () => {
        const transaction = request.result.transaction("programs", "readwrite");
        const store = transaction.objectStore("programs");
        const keys = store.getAllKeys();
        keys.onsuccess = () => store.put(new Uint8Array([0]).buffer, keys.result[0]);
        transaction.oncomplete = () => resolve();
        transaction.onerror = () => reject(transaction.error);
      };
      request.onerror = () => reject(request.error);
    });
    const recoveryRequests = [];
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer) {
        recoveryRequests.push(
          BreraHotReloadTest.decodePacket(new Uint8Array(message.packet)).request.type,
        );
      }
      return postMessage.call(this, message, transfer);
    };
    try {
      const recoveredRuntime = BreraHotReloadTest.createRuntimeController();
      await recoveredRuntime.load({
        profile: "emuEe",
        sources: [
          {
            path: "ERB/DEFERRED_CACHE.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nINPUT\nRETURN\n",
          },
        ],
      });
      recoveredRuntime.dispose();
    } finally {
      Worker.prototype.postMessage = postMessage;
    }
    return { count, requests, recoveryRequests };
  });
  assert.equal(deferredCache.count, 1);
  assert.deepEqual(deferredCache.requests, ["loadArtifact"]);
  assert.deepEqual(deferredCache.recoveryRequests, ["loadArtifact", "loadStreamed"]);
  const concurrentLoad = await page.evaluate(async () => {
    let superseded = false;
    let secondPosted = false;
    let staleProgress = 0;
    let currentProgress = 0;
    const runtime = BreraHotReloadTest.createRuntimeController({
      onCompileProgress() {
        if (!superseded) return;
        if (secondPosted) currentProgress += 1;
        else staleProgress += 1;
      },
    });
    const nonce = crypto.randomUUID();
    const source = (value) => ({
      profile: "emuEe",
      sources: [{
        path: `ERB/CONCURRENT_LOAD_${nonce}_${value}.ERB`,
        layer: 0,
        text: `#DIM VALUE\n@SYSTEM_TITLE\nVALUE = ${value}\nINPUT\nRETURN\n`,
      }],
    });
    let releaseFirstRequest;
    const firstRequest = new Promise((resolve) => { releaseFirstRequest = resolve; });
    const postMessage = Worker.prototype.postMessage;
    let delayed = false;
    Worker.prototype.postMessage = function (message, transfer) {
      const type = message?.packet instanceof ArrayBuffer
        ? BreraHotReloadTest.decodePacket(new Uint8Array(message.packet)).request.type
        : "";
      if (!delayed && type === "loadStreamed") {
        delayed = true;
        releaseFirstRequest();
        setTimeout(() => postMessage.call(this, message, transfer), 100);
        return;
      }
      if (delayed && type === "loadStreamed") secondPosted = true;
      return postMessage.call(this, message, transfer);
    };
    try {
      const stale = runtime.load(source(1));
      await firstRequest;
      superseded = true;
      await runtime.load(source(2));
      await stale;
      await runtime.start();
      return {
        value: (await runtime.inspect()).variables.get("VALUE"),
        staleProgress,
        currentProgress,
      };
    } finally {
      Worker.prototype.postMessage = postMessage;
      runtime.dispose();
    }
  });
  assert.deepEqual(concurrentLoad.value, { type: "int", value: 2 });
  assert.equal(concurrentLoad.staleProgress, 0);
  assert.ok(concurrentLoad.currentProgress > 0);
  const lifecycleRaces = await page.evaluate(async () => {
    const startEvents = [];
    const startRuntime = BreraHotReloadTest.createRuntimeController({
      onEvent(event) { startEvents.push(event.type); },
    });
    await startRuntime.load({
      profile: "emuEe",
      sources: [{ path: "ERB/START.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
    });
    await Promise.all([startRuntime.start(), startRuntime.start()]);
    startRuntime.dispose();

    const reads = [];
    const events = [];
    const hostRuntime = BreraHotReloadTest.createRuntimeController({
      onEvent(event) { events.push(event.type); },
      host: {
        readFile() {
          return new Promise((resolve) => reads.push(resolve));
        },
      },
    });
    await hostRuntime.load({
      profile: "emuEe",
      sources: [{ path: "ERB/HOST.ERB", layer: 0, text: '@SYSTEM_TITLE\nRESULT = EXISTFILE("test.dat")\nINPUT\nRETURN\n' }],
    });
    const running = hostRuntime.start();
    while (reads.length < 1) await new Promise((resolve) => setTimeout(resolve, 0));
    await running;
    const snapshot = await BreraHotReloadTest.snapshotRuntime(hostRuntime);
    await BreraHotReloadTest.restoreRuntime(hostRuntime, snapshot);
    while (reads.length < 2) await new Promise((resolve) => setTimeout(resolve, 0));
    reads[0](null);
    await new Promise((resolve) => setTimeout(resolve, 20));
    const staleAccepted = events.includes("needInput");
    reads[1](Uint8Array.of(1));
    while (BreraHotReloadTest.runtimeState(hostRuntime) !== "waitingInput") {
      await new Promise((resolve) => setTimeout(resolve, 0));
    }
    const result = (await hostRuntime.inspect()).variables.get("RESULT");
    hostRuntime.dispose();
    return {
      needInputs: startEvents.filter((type) => type === "needInput").length,
      staleAccepted,
      result,
    };
  });
  assert.deepEqual(lifecycleRaces, {
    needInputs: 1,
    staleAccepted: false,
    result: { type: "int", value: 1 },
  });
  const hostDisposalDrain = await page.evaluate(async () => {
    let releaseWrite;
    let beginWrite;
    const writing = new Promise((resolve) => { beginWrite = resolve; });
    const writeGate = new Promise((resolve) => { releaseWrite = resolve; });
    let project = "old";
    let hostDisposed = false;
    const mutations = [];
    const runtime = BreraHotReloadTest.createRuntimeController({
      host: {
        async writeFile() {
          beginWrite();
          await writeGate;
          mutations.push(project);
        },
        dispose() { hostDisposed = true; },
      },
    });
    await runtime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/SLOW_SAVE.ERB",
        layer: 0,
        text: '#DIM SAVEDATA VALUE, 2\n@SYSTEM_TITLE\nVALUE:1 = 7\nSAVEDATA 2, "slow"\nRETURN\n',
      }],
    });
    await runtime.start();
    await writing;
    const replaceProject = (async () => {
      await runtime.dispose();
      project = "new";
    })();
    await Promise.resolve();
    const drainedBeforeReplacement = !hostDisposed && project === "old" && mutations.length === 0;
    releaseWrite();
    await replaceProject;
    return { drainedBeforeReplacement, hostDisposed, mutations, project };
  });
  assert.deepEqual(hostDisposalDrain, {
    drainedBeforeReplacement: true,
    hostDisposed: true,
    mutations: ["old"],
    project: "new",
  });
  const hostAbortDrain = await page.evaluate(async () => {
    let beginWrite;
    const writing = new Promise((resolve) => { beginWrite = resolve; });
    let hostDisposed = false;
    const runtime = BreraHotReloadTest.createRuntimeController({
      hostMutationTimeoutMs: 100,
      host: {
        writeFile(_path, _data, signal) {
          beginWrite();
          return new Promise((_, reject) => {
            signal.addEventListener(
              "abort",
              () => reject(new DOMException("cancelled", "AbortError")),
              { once: true },
            );
          });
        },
        dispose() { hostDisposed = true; },
      },
    });
    await runtime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/ABORT_SAVE.ERB",
        layer: 0,
        text: '#DIM SAVEDATA VALUE, 2\n@SYSTEM_TITLE\nVALUE:1 = 8\nSAVEDATA 2, "abort"\nRETURN\n',
      }],
    });
    await runtime.start();
    await writing;
    await runtime.dispose();
    return hostDisposed;
  });
  assert.equal(hostAbortDrain, true);
  const hostDisposalTimeout = await page.evaluate(async () => {
    let releaseWrite;
    let beginWrite;
    const writing = new Promise((resolve) => { beginWrite = resolve; });
    const writeGate = new Promise((resolve) => { releaseWrite = resolve; });
    let project = "old";
    let hostDisposed = false;
    const mutations = [];
    const runtime = BreraHotReloadTest.createRuntimeController({
      hostMutationTimeoutMs: 20,
      host: {
        async writeFile() {
          beginWrite();
          await writeGate;
          mutations.push(project);
        },
        dispose() { hostDisposed = true; },
      },
    });
    await runtime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/STALLED_SAVE.ERB",
        layer: 0,
        text: '#DIM SAVEDATA VALUE, 2\n@SYSTEM_TITLE\nVALUE:1 = 9\nSAVEDATA 2, "stalled"\nRETURN\n',
      }],
    });
    await runtime.start();
    await writing;
    let disposalError = "";
    try {
      await runtime.dispose();
      project = "new";
    } catch (error) {
      disposalError = error.message;
    }
    const replacementBlocked = project === "old" && !hostDisposed && mutations.length === 0;
    releaseWrite();
    while (!hostDisposed) await new Promise((resolve) => setTimeout(resolve, 0));
    await runtime.dispose();
    project = "new";
    return { disposalError, replacementBlocked, mutations, project, hostDisposed };
  });
  assert.match(hostDisposalTimeout.disposalError, /did not stop within 20 ms/);
  assert.deepEqual({ ...hostDisposalTimeout, disposalError: undefined }, {
    disposalError: undefined,
    replacementBlocked: true,
    mutations: ["old"],
    project: "new",
    hostDisposed: true,
  });
  const hostDisposeRetry = await page.evaluate(async () => {
    let calls = 0;
    const runtime = BreraHotReloadTest.createRuntimeController({
      host: {
        dispose() {
          calls += 1;
          if (calls === 1) throw new Error("dispose failed once");
        },
      },
    });
    const first = runtime.dispose().then(
      () => "resolved",
      (error) => error instanceof Error ? error.message : String(error),
    );
    const concurrent = runtime.dispose().then(
      () => "resolved",
      (error) => error instanceof Error ? error.message : String(error),
    );
    const firstResults = await Promise.all([first, concurrent]);
    await runtime.dispose();
    return { calls, firstResults };
  });
  assert.deepEqual(hostDisposeRetry, {
    calls: 2,
    firstResults: ["dispose failed once", "dispose failed once"],
  });
  const restoredPrimitiveInput = await page.evaluate(async () => {
    const events = [];
    let resolveHalt;
    const halted = new Promise((resolve) => {
      resolveHalt = resolve;
    });
    const runtime = BreraHotReloadTest.createRuntimeController({
      onEvent(event) {
        events.push(event.type);
        if (event.type === "halt" || event.type === "fault") resolveHalt();
      },
    });
    await runtime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/RESTORE_PRIMITIVE.ERB",
        layer: 0,
        text: "@SYSTEM_TITLE\nINPUTMOUSEKEY\nRETURN\n",
      }],
    });
    const buffered = await BreraHotReloadTest.submitPrimitiveInput(runtime, {
      eventType: 3,
      value: 65,
      x: 0,
      y: 0,
      mapColor: 0,
      buttonValue: 0n,
      buttonText: null,
    });
    const snapshot = await BreraHotReloadTest.snapshotRuntime(runtime);
    await BreraHotReloadTest.restoreRuntime(runtime, snapshot);
    await runtime.start();
    await new Promise((resolve) => setTimeout(resolve, 25));
    const waiting = BreraHotReloadTest.runtimeState(runtime) === "waitingInput";
    const accepted = await BreraHotReloadTest.submitPrimitiveInput(runtime, {
      eventType: 3,
      value: 65,
      x: 0,
      y: 0,
      mapColor: 0,
      buttonValue: 0n,
      buttonText: null,
    });
    await halted;
    runtime.dispose();
    return { buffered, waiting, accepted, events };
  });
  assert.deepEqual(restoredPrimitiveInput, {
    buffered: false,
    waiting: true,
    accepted: true,
    events: ["outputBatch", "needInput", "halt"],
  });
  const result = await page.evaluate(async () => {
    const events = [];
    const reports = [];
    let resolveHalt;
    const halted = new Promise((resolve) => {
      resolveHalt = resolve;
    });
    let lineLength = 3;
    const runtime = BreraHotReloadTest.createRuntimeController({
      onLoadReport: (report) => reports.push(report),
      onEvent(event) {
        events.push(event);
        if (event.type === "halt" || event.type === "fault") resolveHalt();
      },
      host: {
        lineString(pattern) { return pattern.repeat(lineLength); },
      },
    });
    const bundle = (dimension, message) => ({
      profile: "emuEe",
      dataFiles: [{ path: "_Replace.csv", text: "DRAWLINE文字,-\n" }],
      sources: [
        {
          path: "ERB/RELOAD.ERB",
          layer: 0,
          text: `#DIM STATE, ${dimension}\n@SYSTEM_TITLE\nSTATE = 7\nINPUT\nPRINTSL DRAWLINESTR\nPRINTL ${message}\nPRINTVL STATE\nRETURN\n`,
        },
      ],
    });
    await runtime.load(bundle(2, "old"));
    await runtime.start();
    const initialEvaluation = await BreraHotReloadTest.evaluateRuntimeExpression(
      runtime,
      "STATE + 5",
    );
    await BreraHotReloadTest.hotReloadRuntime(runtime, bundle(2, "new"));
    if (reports.length !== 2) throw new Error("successful reload did not publish a load report");
    lineLength = 5;
    await BreraHotReloadTest.syncRuntimeHostVariables(runtime);
    await runtime.submitInput("0");
    await halted;
    const inspection = await runtime.inspect();
    let rejection;
    try {
      await BreraHotReloadTest.hotReloadRuntime(runtime, bundle(3, "wrong"));
    } catch (error) {
      rejection = {
        name: error.name,
        message: error.message,
        issues: error.issues,
      };
    }
    if (reports.length !== 2) throw new Error("rejected reload replaced the load report");
    runtime.dispose();
    return {
      state: inspection.variables.get("STATE"),
      initialEvaluation,
      output: events
        .filter(({ type }) => type === "outputBatch")
        .flatMap(({ ops }) => ops)
        .map((op) => (op.op === "text" ? op.text : op.op === "newline" ? "\n" : ""))
        .join(""),
      rejection,
    };
  });
  assert.deepEqual(result.state, { type: "int", value: 7 });
  assert.deepEqual(result.initialEvaluation, { type: "int", value: 12 });
  assert.equal(result.output, "-----\nnew\n7\n");
  assert.equal(result.rejection.name, "RuntimeReloadError");
  assert.match(result.rejection.message, /layout is incompatible/);
  assert.equal(result.rejection.issues.some(({ kind }) => kind === "variable"), true);

  const hostWidth = await page.evaluate(async () => {
    const api = BreraHotReloadTest;
    let width = 8;
    let syncRequests = 0;
    let release;
    let delay = false;
    const output = [];
    const postMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      const request = message?.packet instanceof ArrayBuffer
        ? api.decodePacket(message.packet).request : null;
      if (request?.type === "initializeHostVariables") {
        syncRequests++;
        if (delay) {
          delay = false;
          release = () => postMessage.call(this, message, transfer);
          return;
        }
      }
      return postMessage.call(this, message, transfer);
    };
    const runtime = api.createRuntimeController({
      host: { lineString: (pattern) => pattern.repeat(width) },
      onEvent(event) {
        if (event.type === "outputBatch") {
          for (const op of event.ops) if (op.op === "text") output.push(op.text);
        }
      },
    });
    const resize = (value) => {
      width = value;
      api.invalidateRuntimeHostVariables(runtime);
    };
    const evaluate = async () => Number((await api.evaluateRuntimeExpression(runtime, "STRLENS(DRAWLINESTR)")).value);
    try {
      await runtime.load({
        profile: "emuEe",
        sources: [{ path: "HOST_WIDTH.ERB", layer: 0,
          text: "@SYSTEM_TITLE\nWHILE 1\nINPUT\nPRINTSL DRAWLINESTR\nWEND\n" }],
      });
      await runtime.start();
      const initial = await evaluate();
      resize(3);
      const narrowed = await evaluate();
      const before = syncRequests;
      resize(3);
      await evaluate();
      const unchangedRequests = syncRequests - before;
      resize(5);
      const snapshot = await api.snapshotRuntime(runtime);
      resize(7);
      await api.restoreRuntime(runtime, snapshot);
      const restored = await evaluate();
      resize(11);
      await runtime.submitInput("0");
      const inputLine = output.at(-1);
      resize(13);
      delay = true;
      const first = evaluate();
      while (!release) await new Promise((resolve) => setTimeout(resolve, 0));
      resize(17);
      const second = evaluate();
      release();
      const concurrent = await Promise.all([first, second]);
      release = undefined;
      resize(19);
      delay = true;
      const pending = runtime.submitInput("0");
      while (!release) await new Promise((resolve) => setTimeout(resolve, 0));
      await runtime.stop();
      release();
      await pending;
      return { initial, narrowed, unchangedRequests, restored, inputLine, concurrent,
        stopped: api.runtimeState(runtime), outputLines: output.length };
    } finally {
      Worker.prototype.postMessage = postMessage;
      await runtime.dispose();
    }
  });
  assert.deepEqual(hostWidth, {
    initial: 8, narrowed: 3, unchangedRequests: 0, restored: 7,
    inputLine: "-----------", concurrent: [17, 17], stopped: "idle", outputLines: 1,
  });

  const hostResponseWidth = await page.evaluate(async () => {
    const api = BreraHotReloadTest;
    let width = 3;
    let release;
    let finish;
    const done = new Promise((resolve) => { finish = resolve; });
    const output = [];
    const runtime = api.createRuntimeController({
      host: {
        lineString: (pattern) => pattern.repeat(width),
        writeFile: () => new Promise((resolve) => { release = resolve; }),
      },
      onEvent(event) {
        if (event.type === "outputBatch") {
          for (const op of event.ops) if (op.op === "text") output.push(op.text);
        }
        if (event.type === "halt" || event.type === "fault") finish();
      },
    });
    try {
      await runtime.load({ profile: "emuEe", sources: [{ path: "HOST_RESIZE.ERB", layer: 0,
        text: '@SYSTEM_TITLE\nPRINTVL SAVETEXT("text", "note.txt")\nPRINTSL DRAWLINESTR\nRETURN\n' }] });
      await runtime.start();
      while (!release) await new Promise((resolve) => setTimeout(resolve, 0));
      width = 13;
      api.invalidateRuntimeHostVariables(runtime);
      release();
      await done;
      return output;
    } finally { await runtime.dispose(); }
  });
  assert.deepEqual(hostResponseWidth, ["1", "-------------"]);

  const resumedDriveFailure = await page.evaluate(async () => {
    const events = [];
    const unhandled = [];
    const onUnhandled = (event) => {
      unhandled.push(String(event.reason));
      event.preventDefault();
    };
    addEventListener("unhandledrejection", onUnhandled);
    const runtime = BreraHotReloadTest.createRuntimeController({
      onEvent(event) {
        events.push(event);
        if (event.type === "fault") throw new Error("fault callback failure");
      },
    });
    await runtime.load({
      profile: "emuEe",
      sources: [{
        path: "ERB/RESUME_FAILURE.ERB",
        layer: 0,
        text: "@SYSTEM_TITLE\nINPUT\nPRINTL resumed\nRETURN\n",
      }],
    });
    await runtime.start();
    const postMessage = Worker.prototype.postMessage;
    let failNextRun = true;
    Worker.prototype.postMessage = function (message, transfer) {
      const type = message?.packet instanceof ArrayBuffer
        ? BreraHotReloadTest.decodePacket(new Uint8Array(message.packet)).request.type
        : "";
      if (failNextRun && type === "run") {
        failNextRun = false;
        this.onerror?.({ message: "forced resumed drive failure" });
        return;
      }
      return postMessage.call(this, message, transfer);
    };
    let outcome;
    try {
      await runtime.submitInput("0");
      while (BreraHotReloadTest.runtimeState(runtime) !== "faulted") {
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      await new Promise((resolve) => setTimeout(resolve, 0));
      outcome = {
        state: BreraHotReloadTest.runtimeState(runtime),
        event: events.at(-1),
        unhandled: [...unhandled],
      };
    } finally {
      Worker.prototype.postMessage = postMessage;
      runtime.dispose();
      removeEventListener("unhandledrejection", onUnhandled);
    }
    return outcome;
  });
  assert.equal(resumedDriveFailure.state, "faulted");
  assert.equal(resumedDriveFailure.event.type, "fault");
  assert.equal(resumedDriveFailure.event.fault.code, "E_RUNTIME_TRANSPORT");
  assert.match(resumedDriveFailure.event.fault.message, /forced resumed drive failure/);
  assert.deepEqual(resumedDriveFailure.unhandled, []);

  const transactional = await page.evaluate(async () => {
    const runtime = BreraHotReloadTest.createRuntimeController();
    const source = (dimension) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/TRANSACTION.ERB",
        layer: 0,
        text: `#DIM STATE, ${dimension}\n@SYSTEM_TITLE\nTINPUT 80, 9\nRETURN\n@WORK\n#FUNCTION\n#DIM I\nFOR I, 0, 20000\nNEXT\nRETURNF 7\n`,
      }],
    });
    await runtime.load(source(2));
    await runtime.start();
    const task = await BreraHotReloadTest.startAsyncRuntimeTask(runtime, "WORK");
    let rejected = false;
    try {
      await BreraHotReloadTest.hotReloadRuntime(runtime, source(3));
    } catch {
      rejected = true;
    }
    const taskResult = await task.result;

    runtime.dispose();
    const timedRuntime = BreraHotReloadTest.createRuntimeController();
    await timedRuntime.load(source(2));
    await timedRuntime.start();
    const postMessage = Worker.prototype.postMessage;
    Worker.prototype.postMessage = function (message, transfer) {
      const type = message?.packet instanceof ArrayBuffer
        ? BreraHotReloadTest.decodePacket(new Uint8Array(message.packet)).request.type
        : "";
      if (type === "reloadStreamed" || type === "reloadArtifact") {
        setTimeout(() => postMessage.call(this, message, transfer), 100);
        return;
      }
      return postMessage.call(this, message, transfer);
    };
    let timedState;
    try {
      await BreraHotReloadTest.hotReloadRuntime(timedRuntime, source(2));
      timedState = BreraHotReloadTest.runtimeState(timedRuntime);
    } finally {
      Worker.prototype.postMessage = postMessage;
      timedRuntime.dispose();
    }
    return { rejected, taskResult, timedState };
  });
  assert.equal(transactional.rejected, true);
  assert.deepEqual(transactional.taskResult, {
    state: "complete",
    value: { type: "int", value: 7 },
  });
  assert.equal(transactional.timedState, "waitingInput");
  const diagnosticObserver = await page.evaluate(async () => {
    let diagnostics = 0;
    const runtime = BreraHotReloadTest.createRuntimeController({
      onDiagnostic() {
        diagnostics += 1;
        throw new Error("diagnostic observer failed");
      },
    });
    const bundle = (value, deprecated = false) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/DIAGNOSTIC_OBSERVER.ERB",
        layer: 0,
        text: `@SYSTEM_TITLE\nINPUT\n${deprecated ? "LOCAL = MOUSESKIP()\n" : ""}RETURN\n@VALUE()\n#FUNCTION\nRETURNF ${value}\n`,
      }],
    });
    try {
      await runtime.load(bundle(1));
      await runtime.start();
      await BreraHotReloadTest.hotReloadRuntime(runtime, bundle(2, true));
      const main = await BreraHotReloadTest.evaluateRuntimeExpression(runtime, "VALUE()");
      const task = await BreraHotReloadTest.startAsyncRuntimeTask(runtime, "VALUE");
      return {
        diagnostics,
        state: BreraHotReloadTest.runtimeState(runtime),
        main,
        task: await task.result,
      };
    } finally {
      await runtime.dispose();
    }
  });
  assert.ok(diagnosticObserver.diagnostics > 0);
  assert.equal(diagnosticObserver.state, "waitingInput");
  assert.deepEqual(diagnosticObserver.main, { type: "int", value: 2 });
  assert.deepEqual(diagnosticObserver.task, {
    state: "complete",
    value: { type: "int", value: 2 },
  });
  const staleInspection = await page.evaluate(async () => {
    const runtime = BreraHotReloadTest.createRuntimeController();
    const bundle = (value) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/STALE_INSPECTION.ERB",
        layer: 0,
        text: `@SYSTEM_TITLE\nINPUT\nRETURN\n@VALUE()\n#FUNCTION\nRETURNF ${value}\n`,
      }],
    });
    const postMessage = Worker.prototype.postMessage;
    let release;
    try {
      await runtime.load(bundle(1));
      await runtime.start();
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = BreraHotReloadTest.decodePacket(
            new Uint8Array(message.packet),
          ).request;
          if (request.type === "inspect" && !release) {
            const worker = this;
            const onmessage = worker.onmessage;
            worker.onmessage = (event) => {
              if (event.data?.id !== message.id) {
                onmessage?.call(worker, event);
                return;
              }
              release = () => {
                worker.onmessage = onmessage;
                onmessage?.call(worker, event);
              };
            };
          }
        }
        return postMessage.call(this, message, transfer);
      };
      const pending = runtime.inspect();
      while (!release) await new Promise((resolve) => setTimeout(resolve, 0));
      await BreraHotReloadTest.hotReloadRuntime(runtime, bundle(2));
      release();
      let error = "";
      try {
        await pending;
      } catch (caught) {
        error = caught instanceof Error ? caught.message : String(caught);
      }
      const fresh = await runtime.inspect();
      return { error, sources: fresh.sources };
    } finally {
      Worker.prototype.postMessage = postMessage;
      await runtime.dispose();
    }
  });
  assert.equal(staleInspection.error, "runtime changed while inspection was pending");
  assert.deepEqual(staleInspection.sources, ["ERB/STALE_INSPECTION.ERB"]);
  console.log("runtime hot reload ok");
} finally {
  await browser.close();
}
