import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const script = "build/runtime/controller-lifecycle-test.js";
await build({
  stdin: {
    contents:
      'export { abortRuntimeRestore, cancelRuntimeHostMutations, commandRuntimeDebugger, commitRuntimeRestore, configureRuntimeDebugger, createRuntimeController, evaluateRuntimeExpression, finalizeRuntimeRestore, hotReloadRuntime, mutateRuntimeVariables, pauseRuntimeForSelection, prepareRuntimeReplayRollback, prepareRuntimeRestore, restoreRuntime, RuntimeSession, snapshotRuntime, snapshotRuntimeForQuickSave, submitPrimitiveInput, syncRuntimeHostVariables, runtimeState } from "./web/runtime/controller.ts"; export { executeSourceOperation } from "./web/runtime/editor-source-operation.ts"; export { CompileArtifactCache } from "./web/runtime/compile-cache.ts"; export { decodePacket, encodePacket } from "./web/runtime/protocol.ts";',
    resolveDir: process.cwd(),
    sourcefile: "controller-lifecycle-entry.ts",
  },
  outfile: script,
  bundle: true,
  format: "iife",
  globalName: "BreraControllerLifecycleTest",
  platform: "browser",
  target: "chrome120",
  define: { __BRERA_CORE_HASH__: '"controller-lifecycle-test"' },
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ path: script });
  const preparation = await page.evaluate(async () => {
    const api = BreraControllerLifecycleTest;
    const postMessage = Worker.prototype.postMessage;
    let request;
    Worker.prototype.postMessage = function (message, transfer) {
      if (message?.packet instanceof ArrayBuffer) {
        const packet = api.decodePacket(message.packet);
        if (packet.request?.type === "prepareProject") request = packet.request;
      }
      return postMessage.call(this, message, transfer);
    };
    const runtime = new api.RuntimeSession();
    try {
      const { loadLabel: label } = await runtime.prepareProject({
        profile: "emuEe",
        sources: [{ path: "unused.erb", text: "unused", layer: 0 }],
        initialVariables: [{ name: "UNUSED", dimensions: [], value: { type: "int", value: 1 } }],
        dataFiles: [
          { path: "CSV/Item.csv", text: "0,Item" },
          { path: "emuera.config", text: "UseReplaceFile:YES" },
          { path: "CSV/_Replace.csv", text: "Loading message,Preview loading" },
        ],
      });
      return { label, keys: Object.keys(request.bundle).sort(), sourceCount: request.bundle.sources.length, paths: request.dataFiles.map(file => file.path) };
    } finally {
      Worker.prototype.postMessage = postMessage;
      await runtime.dispose();
    }
  });
  assert.deepEqual(preparation.keys, ["profile", "sources"]);
  assert.equal(preparation.sourceCount, 0);
  assert.deepEqual(preparation.paths, ["emuera.config", "CSV/_Replace.csv"]);
  assert.equal(preparation.label, "Preview loading");
  const result = await page.evaluate(async () => {
    const api = BreraControllerLifecycleTest;
    const packetContains = (message, value) => {
      if (!(message?.packet instanceof ArrayBuffer)) return false;
      const bytes = new Uint8Array(message.packet);
      const needle = new TextEncoder().encode(value);
      outer: for (let index = 0; index <= bytes.length - needle.length; index += 1) {
        for (let offset = 0; offset < needle.length; offset += 1) {
          if (bytes[index + offset] !== needle[offset]) continue outer;
        }
        return true;
      }
      return false;
    };
    const waitFor = async (predicate) => {
      while (!predicate()) await new Promise((resolve) => setTimeout(resolve, 0));
    };
    const delayedInputs = async () => {
      const releases = [];
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (
          (packetContains(message, "input") || packetContains(message, "primitiveInput")) &&
          releases.length === 0
        ) {
          releases.push(() => postMessage.call(this, message, transfer));
          return;
        }
        return postMessage.call(this, message, transfer);
      };
      const run = async (source, submit) => {
        const events = [];
        const runtime = api.createRuntimeController({
          onEvent(event) { events.push(event.type); },
        });
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/CANCELLED_INPUT.ERB", layer: 0, text: source }],
        });
        await Promise.race([
          runtime.start(),
          new Promise((_, reject) => setTimeout(() => reject(new Error("runtime start timed out")), 5_000)),
        ]);
        const pending = submit(runtime);
        await waitFor(() => releases.length === 1);
        await runtime.stop();
        releases.shift()();
        const value = await pending;
        await new Promise((resolve) => setTimeout(resolve, 20));
        const state = api.runtimeState(runtime);
        await runtime.dispose();
        return { events, value, state };
      };
      try {
        return {
          value: await run(
            "@SYSTEM_TITLE\nINPUT\nRETURN\n",
            (runtime) => runtime.submitInput("1").then(() => "resolved"),
          ),
          primitive: await run(
            "@SYSTEM_TITLE\nINPUTMOUSEKEY\nRETURN\n",
            (runtime) => api.submitPrimitiveInput(runtime, {
              eventType: 3,
              value: 65,
              x: 0,
              y: 0,
              mapColor: 0,
              buttonValue: 0n,
              buttonText: null,
            }),
          ),
        };
      } finally {
        Worker.prototype.postMessage = postMessage;
      }
    };
    const primitiveBeforeSubmit = async () => {
      const primitive = {
        eventType: 3,
        value: 66,
        x: 0,
        y: 0,
        mapColor: 0,
        buttonValue: 0n,
        buttonText: null,
      };
      const waitForBounded = async (predicate, timeout = 5_000) => {
        const deadline = performance.now() + timeout;
        while (!predicate()) {
          if (performance.now() >= deadline) throw new Error("primitive callback probe timed out");
          await new Promise((resolve) => setTimeout(resolve, 0));
        }
      };
      const run = async (source, action) => {
        const primitiveRequests = [];
        const postMessage = Worker.prototype.postMessage;
        Worker.prototype.postMessage = function (message, transfer) {
          if (message?.packet instanceof ArrayBuffer) {
            const request = api.decodePacket(new Uint8Array(message.packet)).request;
            if (request.type === "primitiveInput") primitiveRequests.push(request);
          }
          return postMessage.call(this, message, transfer);
        };
        const runtime = api.createRuntimeController();
        try {
          await runtime.load({
            profile: "emuEe",
            sources: [{ path: "ERB/PRIMITIVE_BEFORE_SUBMIT.ERB", layer: 0, text: source }],
          });
          await runtime.start();
          await waitForBounded(() => api.runtimeState(runtime) === "waitingInput");
          return await action(runtime, primitiveRequests, waitForBounded);
        } finally {
          Worker.prototype.postMessage = postMessage;
          await runtime.dispose();
        }
      };
      const buffered = await run(
        "@SYSTEM_TITLE\nTWAIT 100, 1\nINPUTMOUSEKEY 15\nRETURN\n",
        async (runtime, primitiveRequests, wait) => {
          let callbackCalls = 0;
          let release;
          const barrier = new Promise((resolve) => { release = resolve; });
          const initial = await api.submitPrimitiveInput(runtime, primitive, async () => {
            callbackCalls += 1;
            await barrier;
            return true;
          });
          const afterInitial = { initial, callbackCalls, requests: primitiveRequests.length };
          await wait(() => callbackCalls === 1);
          const whileBlocked = { callbackCalls, requests: primitiveRequests.length, state: api.runtimeState(runtime) };
          release();
          await wait(() => primitiveRequests.length === 1);
          await wait(() => api.runtimeState(runtime) === "halted");
          return { afterInitial, whileBlocked, finalRequests: primitiveRequests.length };
        },
      );
      const staleStage = await run(
        "@SYSTEM_TITLE\nTWAIT 100, 1\nINPUTMOUSEKEY 15\nRETURN\n",
        async (runtime, primitiveRequests, wait) => {
          let callbackCalls = 0;
          let release;
          const barrier = new Promise((resolve) => { release = resolve; });
          const initial = await api.submitPrimitiveInput(runtime, primitive, async () => {
            callbackCalls += 1;
            await barrier;
            return true;
          });
          await wait(() => callbackCalls === 1);
          const replacement = await api.submitPrimitiveInput(runtime, primitive);
          await wait(() => api.runtimeState(runtime) === "halted");
          release();
          await new Promise((resolve) => setTimeout(resolve, 20));
          return { initial, callbackCalls, replacement, requests: primitiveRequests.length, state: api.runtimeState(runtime) };
        },
      );
      const staleLifecycle = await run(
        "@SYSTEM_TITLE\nTWAIT 100, 1\nINPUTMOUSEKEY 15\nRETURN\n",
        async (runtime, primitiveRequests, wait) => {
          let callbackCalls = 0;
          let release;
          const barrier = new Promise((resolve) => { release = resolve; });
          const initial = await api.submitPrimitiveInput(runtime, primitive, async () => {
            callbackCalls += 1;
            await barrier;
            return true;
          });
          await wait(() => callbackCalls === 1);
          await runtime.stop();
          release();
          await new Promise((resolve) => setTimeout(resolve, 20));
          return { initial, callbackCalls, requests: primitiveRequests.length, state: api.runtimeState(runtime) };
        },
      );
      const guards = await run(
        "@SYSTEM_TITLE\nINPUTMOUSEKEY\nRETURN\n",
        async (runtime, primitiveRequests, wait) => {
          const rejected = await api.submitPrimitiveInput(runtime, primitive, () => false);
          const afterRejected = { state: api.runtimeState(runtime), requests: primitiveRequests.length };
          const bypassed = await api.submitPrimitiveInput(runtime, primitive);
          await wait(() => api.runtimeState(runtime) === "halted");
          return { rejected, afterRejected, bypassed, requests: primitiveRequests.length };
        },
      );
      return { buffered, staleStage, staleLifecycle, guards };
    };
    const delayedMutation = async () => {
      let releaseCodec;
      let codecStarted;
      const codecPending = new Promise((resolve) => { codecStarted = resolve; });
      let delayNextRequest = false;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (delayNextRequest && !releaseCodec) {
          delayNextRequest = false;
          const worker = this;
          const id = message.id;
          releaseCodec = () => {
            const packet = api.encodePacket({ type: "bytes", data: Uint8Array.of(1) });
            worker.onmessage?.({ data: { id, packet } });
          };
          return;
        }
        return postMessage.call(this, message, transfer);
      };
      try {
        let writes = 0;
        const runtime = api.createRuntimeController({
          hostMutationTimeoutMs: 100,
          onEvent(event) {
            if (event.type === "hostRequest" && event.request.kind === "writeSaveData") {
              delayNextRequest = true;
              codecStarted();
            }
          },
          host: { async writeFile() { writes += 1; } },
        });
        await runtime.load({
          profile: "emuEe",
          sources: [{
            path: "ERB/CANCELLED_REPLAY_WRITE.ERB",
            layer: 0,
            text: '#DIM SAVEDATA VALUE, 2\n@SYSTEM_TITLE\nVALUE:1 = 7\nSAVEDATA 2, "cancelled"\nRETURN\n',
          }],
        });
        await Promise.race([
          runtime.start(),
          new Promise((_, reject) => setTimeout(() => reject(new Error("mutation runtime start timed out")), 5_000)),
        ]);
        const caught = await Promise.race([
          codecPending.then(() => true),
          new Promise((resolve) => setTimeout(() => resolve(false), 1_000)),
        ]);
        if (!caught) {
          await runtime.dispose();
          throw new Error("codec request not observed");
        }
        api.cancelRuntimeHostMutations(runtime);
        releaseCodec();
        await Promise.race([
          waitFor(() => api.runtimeState(runtime) === "faulted"),
          new Promise((_, reject) => setTimeout(() => reject(new Error(`cancelled mutation did not fault: ${api.runtimeState(runtime)}`)), 1_000)),
        ]);
        await runtime.dispose();
        return writes;
      } finally {
        Worker.prototype.postMessage = postMessage;
      }
    };
    const lifecycleOrdering = async () => {
      let release;
      let delayed = "stop";
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (delayed && packetContains(message, delayed) && !release) {
          const worker = this;
          release = () => postMessage.call(worker, message, transfer);
          return;
        }
        return postMessage.call(this, message, transfer);
      };
      const bundle = {
        profile: "emuEe",
        sources: [{
          path: "ERB/LIFECYCLE_ORDER.ERB",
          layer: 0,
          text: "#DIM VALUE\n@SYSTEM_TITLE\nVALUE = 2\nINPUT\nRETURN\n",
        }],
      };
      const runtime = api.createRuntimeController();
      try {
        await runtime.load(bundle);
        const stopping = runtime.stop();
        await waitFor(() => Boolean(release));
        const loadingAfterStop = runtime.load(bundle);
        release();
        release = null;
        await Promise.all([stopping, loadingAfterStop]);
        await runtime.start();
        const afterStop = api.runtimeState(runtime);
        const snapshot = await api.snapshotRuntime(runtime);
        await runtime.submitInput("0");

        delayed = "restore";
        const restoring = api.restoreRuntime(runtime, snapshot);
        await waitFor(() => Boolean(release));
        const loadingAfterRestore = runtime.load(bundle);
        release();
        release = null;
        await Promise.all([restoring, loadingAfterRestore]);
        await runtime.start();
        return { afterStop, afterRestore: api.runtimeState(runtime) };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const staleDebugReply = async () => {
      let release;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "debugCommand" && request.command === "continue") {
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
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{
            path: "ERB/DEBUG_LIFECYCLE.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nPRINTL paused\nRETURN\n",
          }],
        });
        await api.configureRuntimeDebugger(runtime, [{
          id: 1,
          source: 0,
          line: 2,
          condition: null,
          enabled: true,
        }]);
        await runtime.start();
        await waitFor(() => api.runtimeState(runtime) === "paused");
        const command = api.commandRuntimeDebugger(runtime, "continue");
        await waitFor(() => Boolean(release));
        await runtime.stop();
        release();
        await command;
        await new Promise((resolve) => setTimeout(resolve, 20));
        return api.runtimeState(runtime);
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const staleDebugErrors = async () => {
      const results = {};
      for (const action of ["stop", "load", "dispose"]) {
        let release;
        const postMessage = Worker.prototype.postMessage;
        Worker.prototype.postMessage = function (message, transfer) {
          if (message?.packet instanceof ArrayBuffer) {
            const request = api.decodePacket(new Uint8Array(message.packet)).request;
            if (request.type === "debugCommand" && request.command === "continue") {
              const worker = this;
              release = () => {
                const packet = api.encodePacket({
                  type: "error",
                  message: "stale debug command error",
                });
                worker.onmessage?.({
                  data: { id: message.id, packet: packet.slice().buffer },
                });
              };
              return;
            }
          }
          return postMessage.call(this, message, transfer);
        };
        const runtime = api.createRuntimeController();
        const bundle = {
          profile: "emuEe",
          sources: [{
            path: `ERB/STALE_DEBUG_ERROR_${action.toUpperCase()}.ERB`,
            layer: 0,
            text: "@SYSTEM_TITLE\nPRINTL paused\nRETURN\n",
          }],
        };
        try {
          await runtime.load(bundle);
          await api.configureRuntimeDebugger(runtime, [{
            id: 1,
            source: 0,
            line: 2,
            condition: null,
            enabled: true,
          }]);
          await runtime.start();
          await waitFor(() => api.runtimeState(runtime) === "paused");
          const command = api.commandRuntimeDebugger(runtime, "continue");
          await waitFor(() => Boolean(release));
          if (action === "stop") await runtime.stop();
          else if (action === "load") await runtime.load(bundle);
          release();
          if (action === "dispose") await runtime.dispose();
          await command;
          results[action] = action === "dispose" ? "disposed" : api.runtimeState(runtime);
        } finally {
          Worker.prototype.postMessage = postMessage;
          await runtime.dispose();
        }
      }
      return results;
    };
    const concurrentDebugCommands = async () => {
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{
            path: "ERB/CONCURRENT_DEBUG.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nPRINTL paused\nRETURN\n",
          }],
        });
        await api.configureRuntimeDebugger(runtime, [{
          id: 1,
          source: 0,
          line: 2,
          condition: null,
          enabled: true,
        }]);
        await runtime.start();
        await waitFor(() => api.runtimeState(runtime) === "paused");
        const continued = api.commandRuntimeDebugger(runtime, "continue");
        const stepped = api.commandRuntimeDebugger(runtime, "stepInto").then(
          () => "",
          (error) => error instanceof Error ? error.message : String(error),
        );
        await continued;
        const stepError = await stepped;
        await waitFor(() => api.runtimeState(runtime) === "halted");
        return { stepError, state: api.runtimeState(runtime) };
      } finally {
        await runtime.dispose();
      }
    };
    const observerIsolation = async () => {
      const events = [];
      const runtime = api.createRuntimeController({
        onEvent(event) {
          events.push(event.type);
          if (event.type === "needInput") throw new Error("event observer failed");
        },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/EVENT_OBSERVER.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        const waiting = api.runtimeState(runtime);
        await runtime.submitInput("0");
        await waitFor(() => api.runtimeState(runtime) === "halted");
        return { waiting, events };
      } finally {
        await runtime.dispose();
      }
    };
    const synchronousObserverInput = async () => {
      let runtime;
      let state = "";
      let resolveSubmission;
      const submission = new Promise((resolve) => { resolveSubmission = resolve; });
      runtime = api.createRuntimeController({
        onEvent(event) {
          if (event.type !== "needInput") return;
          state = api.runtimeState(runtime);
          void runtime.submitInput("0").then(
            () => resolveSubmission(""),
            (error) => resolveSubmission(error instanceof Error ? error.message : String(error)),
          );
        },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/SYNC_OBSERVER_INPUT.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        const error = await submission;
        await waitFor(() => api.runtimeState(runtime) === "halted");
        return { state, error, finalState: api.runtimeState(runtime) };
      } finally {
        await runtime.dispose();
      }
    };
    const readOnlyHostDisposal = async () => {
      let releaseRead;
      let resolveStarted;
      let hostDisposed = false;
      let completedAfterDispose = false;
      const started = new Promise((resolve) => { resolveStarted = resolve; });
      const readGate = new Promise((resolve) => { releaseRead = resolve; });
      const runtime = api.createRuntimeController({
        host: {
          async readFile() {
            resolveStarted();
            await readGate;
            completedAfterDispose = hostDisposed;
            return null;
          },
          dispose() { hostDisposed = true; },
        },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/READ_DISPOSAL.ERB", layer: 0, text: '@SYSTEM_TITLE\nRESULT = EXISTFILE("held")\nRETURN\n' }],
        });
        await runtime.start();
        await started;
        let settled = false;
        const disposing = runtime.dispose().then(() => { settled = true; });
        await new Promise((resolve) => setTimeout(resolve, 0));
        const pending = !settled && !hostDisposed;
        releaseRead();
        await disposing;
        return { pending, hostDisposed, completedAfterDispose };
      } finally {
        await runtime.dispose();
      }
    };
    const stalledReadOnlyHostDisposal = async () => {
      let resolveStarted;
      let hostDisposed = false;
      const started = new Promise((resolve) => { resolveStarted = resolve; });
      const runtime = api.createRuntimeController({
        hostMutationTimeoutMs: 20,
        host: {
          readFile() {
            resolveStarted();
            return new Promise(() => {});
          },
          dispose() { hostDisposed = true; },
        },
      });
      await runtime.load({
        profile: "emuEe",
        sources: [{ path: "ERB/STALLED_READ_DISPOSAL.ERB", layer: 0, text: '@SYSTEM_TITLE\nRESULT = EXISTFILE("held")\nRETURN\n' }],
      });
      await runtime.start();
      await started;
      let error = "";
      try {
        await runtime.dispose();
      } catch (caught) {
        error = caught instanceof Error ? caught.message : String(caught);
      }
      return { error, hostDisposed };
    };
    const hostObserverIsolation = async () => {
      const runtime = new api.RuntimeSession({}, {
        hostExchange() { throw new Error("host observer failed"); },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/HOST_OBSERVER.ERB", layer: 0, text: "@SYSTEM_TITLE\nAWAIT 1\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        await waitFor(() => api.runtimeState(runtime) === "waitingInput");
        return api.runtimeState(runtime);
      } finally {
        await runtime.dispose();
      }
    };
    const cancelledGraphicsSave = async () => {
      let started;
      let aborted = false;
      const pending = new Promise((resolve) => { started = resolve; });
      const runtime = api.createRuntimeController({
        host: {
          async graphics(command, _arguments, signal) {
            if (command !== "save") return 1;
            started();
            return new Promise((resolve, reject) => {
              signal?.addEventListener("abort", () => {
                aborted = true;
                reject(signal.reason);
              }, { once: true });
            });
          },
        },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/GRAPHICS_SAVE.ERB", layer: 0, text: "@SYSTEM_TITLE\nRESULT = GSAVE(1, 42)\nRETURN\n" }],
        });
        await runtime.start();
        await pending;
        await runtime.stop();
        return { aborted, state: api.runtimeState(runtime) };
      } finally {
        await runtime.dispose();
      }
    };
    const staleMediaMutations = async () => {
      const cases = [
        { name: "audio", source: 'PLAYBGM "held.ogg"', capability: "audio", result: 1 },
        { name: "background", source: "SETBGIMAGE BG, 5, 128", capability: "setBackgroundImage", result: undefined },
        { name: "graphics", source: "PRINTVL GCREATE(1, 1, 1)", capability: "graphics", result: 1 },
      ];
      const results = {};
      for (const action of ["stop", "load", "restore"]) {
        for (const entry of cases) {
          let started;
          let commits = 0;
          let aborts = 0;
          const pending = new Promise((resolve) => { started = resolve; });
          const mutate = (...arguments_) => {
            const signal = arguments_.at(-1);
            started();
            return new Promise((resolve) => {
              const timer = setTimeout(() => {
                commits += 1;
                resolve(entry.result);
              }, 50);
              signal?.addEventListener("abort", () => {
                aborts += 1;
                clearTimeout(timer);
                resolve(entry.result);
              }, { once: true });
            });
          };
          const runtime = api.createRuntimeController({
            host: {
              [entry.capability]: entry.name === "graphics"
                ? (command, arguments_, signal) => {
                  if (command === "created") return Promise.resolve(0);
                  if (command !== "create") throw new Error(`unexpected graphics command: ${command}`);
                  return mutate(signal);
                }
                : mutate,
            },
          });
          const bundle = {
            profile: "emuEe",
            sources: [{
              path: `ERB/STALE_${entry.name.toUpperCase()}_${action.toUpperCase()}.ERB`,
              layer: 0,
              text: `@SYSTEM_TITLE\nINPUT\n${entry.source}\nRETURN\n`,
            }],
          };
          try {
            await runtime.load(bundle);
            await runtime.start();
            await waitFor(() => api.runtimeState(runtime) === "waitingInput");
            const snapshot = await api.snapshotRuntime(runtime);
            await runtime.submitInput("0");
            await pending;
            if (action === "stop") await runtime.stop();
            else if (action === "load") await runtime.load(bundle);
            else await api.restoreRuntime(runtime, snapshot);
            await new Promise((resolve) => setTimeout(resolve, 75));
            results[`${action}:${entry.name}`] = { aborts, commits };
          } finally {
            await runtime.dispose();
          }
        }
      }
      return results;
    };
    const compileProgressIsolation = async () => {
      let progress = 0;
      const runtime = api.createRuntimeController({
        onCompileProgress() {
          progress += 1;
          throw new Error("progress observer failed");
        },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/PROGRESS_OBSERVER.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        return { observed: progress > 0, state: api.runtimeState(runtime) };
      } finally {
        await runtime.dispose();
      }
    };
    const timeoutFault = async () => {
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "timeout") {
            const worker = this;
            queueMicrotask(() => {
              const packet = api.encodePacket({ type: "error", message: "forced timeout failure" });
              worker.onmessage?.({ data: { id: message.id, packet: packet.slice().buffer } });
            });
            return;
          }
        }
        return postMessage.call(this, message, transfer);
      };
      const events = [];
      const runtime = api.createRuntimeController({
        onEvent(event) { events.push(event); },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/TIMEOUT_FAULT.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 1, 0\nRETURN\n" }],
        });
        await runtime.start();
        await waitFor(() => api.runtimeState(runtime) === "faulted");
        const faults = events.filter(({ type }) => type === "fault");
        return {
          state: api.runtimeState(runtime),
          faults: faults.length,
          code: faults[0]?.fault.code,
          message: faults[0]?.fault.message,
        };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const deadWorkerWhileInput = async () => {
      let worker = null;
      const events = [];
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function(message, transfer) {
        worker = this;
        return postMessage.call(this, message, transfer);
      };
      const runtime = api.createRuntimeController({
        onEvent(event) { events.push(event.type); },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/DEAD_WORKER_INPUT.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        worker?.onerror?.({ message: "forced worker failure" });
        await waitFor(() => api.runtimeState(runtime) === "faulted");
        let reloadError = "";
        try {
          await runtime.load({
            profile: "emuEe",
            sources: [{ path: "ERB/AFTER_FAILURE.ERB", layer: 0, text: "@SYSTEM_TITLE\nRETURN\n" }],
          });
        } catch (error) {
          reloadError = String(error);
        }
        if (!reloadError.includes("forced worker failure")) throw new Error("dead worker load did not reject");
        return { state: api.runtimeState(runtime), events };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const pausedTimedInput = async () => {
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/PAUSED_TIMED_INPUT.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 300, 0\nRETURN\n" }],
        });
        await runtime.start();
        await new Promise((resolve) => setTimeout(resolve, 40));
        const pause = api.pauseRuntimeForSelection(runtime);
        await pause.ready;
        const held = api.runtimeState(runtime);
        await new Promise((resolve) => setTimeout(resolve, 360));
        const stillHeld = api.runtimeState(runtime);
        const resumedAt = performance.now();
        await Promise.all([pause.resume(), waitFor(() => api.runtimeState(runtime) === "halted")]);
        return { held, stillHeld, resumedMs: performance.now() - resumedAt };
      } finally {
        await runtime.dispose();
      }
    };
    const pausedRestore = async () => {
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/PAUSED_RESTORE.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 300, 0\nRETURN\n" }],
        });
        await runtime.start();
        const snapshot = await api.snapshotRuntime(runtime);
        const pause = api.pauseRuntimeForSelection(runtime);
        await pause.ready;
        await api.restoreRuntime(runtime, snapshot);
        await new Promise((resolve) => setTimeout(resolve, 360));
        const held = api.runtimeState(runtime);
        const resumedAt = performance.now();
        await Promise.all([pause.resume(), waitFor(() => api.runtimeState(runtime) === "halted")]);
        return { held, resumedMs: performance.now() - resumedAt };
      } finally {
        await runtime.dispose();
      }
    };
    const delayedRunPause = async () => {
      let release;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function(message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "run" && !release) {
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
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/DELAYED_RUN_PAUSE.ERB", layer: 0, text: "@SYSTEM_TITLE\nPRINTL before\nTINPUT 300, 0\nRETURN\n" }],
        });
        const started = runtime.start();
        await waitFor(() => Boolean(release));
        const pause = api.pauseRuntimeForSelection(runtime);
        release();
        await pause.ready;
        const held = api.runtimeState(runtime);
        await new Promise((resolve) => setTimeout(resolve, 360));
        const stillHeld = api.runtimeState(runtime);
        await pause.resume();
        await started;
        return { held, stillHeld, after: api.runtimeState(runtime) };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const pausedRestoreAbort = async () => {
      let release;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function(message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "restorePrepare" && !release) {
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
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/PAUSED_RESTORE_ABORT.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 300, 0\nRETURN\n" }],
        });
        await runtime.start();
        const snapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const pause = api.pauseRuntimeForSelection(runtime);
        await pause.ready;
        const preparing = api.prepareRuntimeRestore(runtime, snapshot);
        await waitFor(() => Boolean(release));
        release();
        const transaction = await preparing;
        await api.abortRuntimeRestore(transaction);
        await new Promise((resolve) => setTimeout(resolve, 360));
        const held = api.runtimeState(runtime);
        const resumedAt = performance.now();
        await Promise.all([pause.resume(), waitFor(() => api.runtimeState(runtime) === "halted")]);
        return { held, resumedMs: performance.now() - resumedAt };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const pauseResumeReplacement = async () => {
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/PAUSE_RESUME_REPLACEMENT.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 300, 0\nRETURN\n" }],
        });
        await runtime.start();
        const first = api.pauseRuntimeForSelection(runtime);
        await first.ready;
        const oldResume = first.resume();
        const replacement = api.pauseRuntimeForSelection(runtime);
        await oldResume;
        const held = api.runtimeState(runtime);
        await replacement.resume();
        await waitFor(() => api.runtimeState(runtime) === "halted");
        return { held, final: api.runtimeState(runtime) };
      } finally {
        await runtime.dispose();
      }
    };
    const pausedHotReload = async () => {
      const runtime = api.createRuntimeController();
      const bundle = {
        profile: "emuEe",
        sources: [{ path: "ERB/PAUSED_HOT_RELOAD.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 300, 0\nRETURN\n" }],
      };
      try {
        await runtime.load(bundle);
        await runtime.start();
        await new Promise((resolve) => setTimeout(resolve, 40));
        const pause = api.pauseRuntimeForSelection(runtime);
        await pause.ready;
        await api.hotReloadRuntime(runtime, bundle);
        await new Promise((resolve) => setTimeout(resolve, 360));
        const held = api.runtimeState(runtime);
        const resumedAt = performance.now();
        await Promise.all([pause.resume(), waitFor(() => api.runtimeState(runtime) === "halted")]);
        return { held, resumedMs: performance.now() - resumedAt };
      } finally {
        await runtime.dispose();
      }
    };
    const restoreFailurePauseCleanup = async () => {
      const run = async (requestType) => {
        let failed = false;
        const postMessage = Worker.prototype.postMessage;
        Worker.prototype.postMessage = function(message, transfer) {
          if (message?.packet instanceof ArrayBuffer && !failed) {
            const request = api.decodePacket(new Uint8Array(message.packet)).request;
            if (request.type === requestType) {
              failed = true;
              const worker = this;
              queueMicrotask(() => worker.onerror?.({ message: `forced ${requestType} failure` }));
            }
          }
          return postMessage.call(this, message, transfer);
        };
        const runtime = api.createRuntimeController();
        try {
          const bundle = {
            profile: "emuEe",
            sources: [{ path: `ERB/RESTORE_FAILURE_${requestType}.ERB`, layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
          };
          await runtime.load(bundle);
          await runtime.start();
          const snapshot = await api.snapshotRuntimeForQuickSave(runtime);
          const pause = api.pauseRuntimeForSelection(runtime);
          await pause.ready;
          const transaction = await api.prepareRuntimeRestore(runtime, snapshot);
          let error = "";
          try {
            await api.commitRuntimeRestore(transaction);
            if (requestType === "restoreFinalize") await api.finalizeRuntimeRestore(transaction);
          } catch (caught) {
            error = caught instanceof Error ? caught.message : String(caught);
          }
          await Promise.race([
            pause.resume(),
            new Promise((_, reject) => setTimeout(() => reject(new Error("selection pause did not resolve after restore failure")), 1_000)),
          ]);
          return { state: api.runtimeState(runtime), error };
        } finally {
          Worker.prototype.postMessage = postMessage;
          await runtime.dispose();
        }
      };
      return {
        commit: await run("restoreCommit"),
        finalize: await run("restoreFinalize"),
      };
    };
    const abortedHostWait = async () => {
      let started;
      let aborted = false;
      const pending = new Promise((resolve) => { started = resolve; });
      const runtime = api.createRuntimeController({
        host: {
          readFile(_path, signal) {
            started();
            return new Promise((resolve, reject) => {
              signal?.addEventListener("abort", () => {
                aborted = true;
                reject(signal.reason);
              }, { once: true });
            });
          },
        },
      });
      await runtime.load({
        profile: "emuEe",
        sources: [{ path: "ERB/HOST_WAIT_ABORT.ERB", layer: 0, text: '@SYSTEM_TITLE\nPRINTVL EXISTFILE("held.dat")\nRETURN\n' }],
      });
      await runtime.start();
      await pending;
      await runtime.dispose();
      return aborted;
    };
    const invalidStreamedSource = async () => {
      const runtime = api.createRuntimeController();
      let error = "";
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/INVALID_TEXT.ERB", layer: 0, text: 42 }],
        });
      } catch (caught) {
        error = caught instanceof Error ? caught.message : String(caught);
      }
      await runtime.load({
        profile: "emuEe",
        sources: [{ path: "ERB/VALID_TEXT.ERB", layer: 0, text: "@SYSTEM_TITLE\nRETURN\n" }],
      });
      const state = api.runtimeState(runtime);
      await runtime.dispose();
      return { error, state };
    };
    const restoredTimeoutRemaining = async () => {
      let resolveInput;
      let resolveHalt;
      const inputReady = new Promise((resolve) => { resolveInput = resolve; });
      const halted = new Promise((resolve) => { resolveHalt = resolve; });
      const runtime = api.createRuntimeController({
        onEvent(event) {
          if (event.type === "needInput") resolveInput();
          if (event.type === "halt") resolveHalt();
        },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/TIMEOUT_SNAPSHOT.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 500, 0\nRETURN\n" }],
        });
        await runtime.start();
        await inputReady;
        await new Promise((resolve) => setTimeout(resolve, 200));
        const snapshot = await api.snapshotRuntime(runtime);
        await new Promise((resolve) => setTimeout(resolve, 50));
        const restoredAt = performance.now();
        await api.restoreRuntime(runtime, snapshot);
        await halted;
        return performance.now() - restoredAt;
      } finally {
        await runtime.dispose();
      }
    };
    const clampedTimeoutRemaining = async () => {
      let resolveInput;
      let resolveHalt;
      const inputReady = new Promise((resolve) => { resolveInput = resolve; });
      const halted = new Promise((resolve) => { resolveHalt = resolve; });
      const runtime = api.createRuntimeController({
        onEvent(event) {
          if (event.type === "needInput") resolveInput();
          if (event.type === "halt") resolveHalt();
        },
      });
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/TIMEOUT_CLAMP.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 200, 0\nRETURN\n" }],
        });
        await runtime.start();
        await inputReady;
        const snapshot = api.decodePacket(await api.snapshotRuntime(runtime));
        snapshot.inputTimeoutRemaining = 4_000;
        const restoredAt = performance.now();
        await api.restoreRuntime(runtime, api.encodePacket(snapshot));
        await halted;
        return performance.now() - restoredAt;
      } finally {
        await runtime.dispose();
      }
    };
    const staleSnapshot = async () => {
      let release;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "snapshot" && !release) {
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
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/STALE_SNAPSHOT.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        const snapshot = api.snapshotRuntime(runtime);
        await waitFor(() => Boolean(release));
        await runtime.submitInput("0");
        release();
        try {
          await snapshot;
          return "";
        } catch (error) {
          return error instanceof Error ? error.message : String(error);
        }
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const staleEvaluationReload = async () => {
      const bundle = (value) => ({
        profile: "emuEe",
        sources: [{
          path: "ERB/STALE_EVALUATION_RELOAD.ERB",
          layer: 0,
          text: `#DIM A\n@SYSTEM_TITLE\nA = 1\nINPUT\nRETURN\n@VALUE\n#FUNCTION\nRETURNF ${value}\n`,
        }],
      });
      const runtime = api.createRuntimeController();
      try {
        await runtime.load(bundle(1));
        await runtime.start();
        const evaluation = api.evaluateRuntimeExpression(runtime, "VALUE()");
        const reload = api.hotReloadRuntime(runtime, bundle(3));
        let error = "";
        try {
          await evaluation;
        } catch (caught) {
          error = caught instanceof Error ? caught.message : String(caught);
        }
        const state = api.runtimeState(runtime);
        await reload;
        const current = await api.evaluateRuntimeExpression(runtime, "VALUE()");
        return { error, state, current };
      } finally {
        await runtime.dispose();
      }
    };
    const quickSnapshotTimeout = async () => {
      let release;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "snapshot" && !release) {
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
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{
            path: "ERB/QUICK_SNAPSHOT_TIMEOUT.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nTINPUT 50, 0\nRETURN\n",
          }],
        });
        await runtime.start();
        const snapshot = api.snapshotRuntimeForQuickSave(runtime);
        let duplicateError = "";
        try {
          await api.snapshotRuntimeForQuickSave(runtime);
        } catch (error) {
          duplicateError = error instanceof Error ? error.message : String(error);
        }
        if (duplicateError !== "quick snapshot is already pending") return "duplicate-missing";
        await waitFor(() => Boolean(release));
        await new Promise((resolve) => setTimeout(resolve, 100));
        release();
        const encoded = await snapshot;
        const decoded = api.decodePacket(encoded);
        return decoded.inputTimeoutRemaining > 0 ? "ok" : "missing-timeout";
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const quickSnapshotInputChange = async () => {
      const releases = [];
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "snapshot") {
            const worker = this;
            const onmessage = worker.onmessage;
            worker.onmessage = (event) => {
              if (event.data?.id !== message.id) {
                onmessage?.call(worker, event);
                return;
              }
              releases.push(() => {
                worker.onmessage = onmessage;
                onmessage?.call(worker, event);
              });
            };
          }
        }
        return postMessage.call(this, message, transfer);
      };
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{
            path: "ERB/QUICK_SNAPSHOT_INPUT_CHANGE.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nTINPUT 50, 0\nTINPUT 1000, 0\nRETURN\n",
          }],
        });
        await runtime.start();
        const oldSnapshot = api.snapshotRuntimeForQuickSave(runtime);
        await waitFor(() => releases.length === 1);
        await runtime.submitInput("0");
        const newSnapshot = api.snapshotRuntime(runtime);
        await waitFor(() => releases.length === 2);
        releases[1]();
        const decoded = api.decodePacket(await newSnapshot);
        releases[0]();
        let oldError = "";
        try {
          await oldSnapshot;
        } catch (error) {
          oldError = error instanceof Error ? error.message : String(error);
        }
        return {
          timeout: decoded.inputTimeoutRemaining,
          oldError,
        };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const quickSnapshotReloadRace = async () => {
      const releases = [];
      let interceptSnapshot = true;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "snapshot" && interceptSnapshot) {
            interceptSnapshot = false;
            const worker = this;
            const onmessage = worker.onmessage;
            worker.onmessage = (event) => {
              if (event.data?.id !== message.id) {
                onmessage?.call(worker, event);
                return;
              }
              releases.push(() => {
                worker.onmessage = onmessage;
                onmessage?.call(worker, event);
              });
            };
          }
        }
        return postMessage.call(this, message, transfer);
      };
      const runtime = api.createRuntimeController();
      const bundle = (timeout) => ({
        profile: "emuEe",
        sources: [{
          path: "ERB/QUICK_SNAPSHOT_RELOAD.ERB",
          layer: 0,
          text: `@SYSTEM_TITLE\nTINPUT ${timeout}, 0\nRETURN\n`,
        }],
      });
      try {
        await runtime.load(bundle(1_000));
        await runtime.start();
        const oldSnapshot = api.snapshotRuntimeForQuickSave(runtime);
        await waitFor(() => releases.length === 1);
        await new Promise((resolve) => setTimeout(resolve, 1_100));
        const reload = api.hotReloadRuntime(runtime, bundle(1_000));
        await reload;
        releases[0]();
        let oldError = "";
        try {
          await oldSnapshot;
        } catch (error) {
          oldError = error instanceof Error ? error.message : String(error);
        }
        const currentSnapshot = api.decodePacket(await api.snapshotRuntime(runtime));
        return {
          timeout: currentSnapshot.inputTimeoutRemaining,
          oldError,
        };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const transactionalRestore = async () => {
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/TRANSACTIONAL_RESTORE.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        const snapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const transaction = await api.prepareRuntimeRestore(runtime, snapshot);
        const stale = {
          ...transaction,
          transactionId: typeof transaction.transactionId === "bigint"
            ? transaction.transactionId + 1n
            : transaction.transactionId + 1,
        };
        let staleError = "";
        try {
          await api.commitRuntimeRestore(stale);
        } catch (error) {
          staleError = error instanceof Error ? error.message : String(error);
        }
        await api.commitRuntimeRestore(transaction);
        await api.abortRuntimeRestore(transaction);
        return { state: api.runtimeState(runtime), staleError };
      } finally {
        await runtime.dispose();
      }
    };
    const stalePrepareReplacement = async () => {
      let release;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "restorePrepare" && !release) {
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
      const runtime = api.createRuntimeController();
      const bundle = {
        profile: "emuEe",
        sources: [{
          path: "ERB/STALE_PREPARE_REPLACEMENT.ERB",
          layer: 0,
          text: "@SYSTEM_TITLE\nINPUT\nRETURN\n",
        }],
      };
      try {
        await runtime.load(bundle);
        await runtime.start();
        const snapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const oldPrepare = api.prepareRuntimeRestore(runtime, snapshot);
        await waitFor(() => Boolean(release));
        await runtime.load(bundle);
        await runtime.start();
        const replacementSnapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const replacement = await api.prepareRuntimeRestore(runtime, replacementSnapshot);
        release();
        let oldError = "";
        try {
          await oldPrepare;
        } catch (error) {
          oldError = error instanceof Error ? error.message : String(error);
        }
        await api.commitRuntimeRestore(replacement);
        await api.abortRuntimeRestore(replacement);
        return { oldError, state: api.runtimeState(runtime) };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const staleRestoreResponseReplacement = async (type) => {
      let release;
      let publications = 0;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === type && !release) {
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
      const runtime = api.createRuntimeController();
      const bundle = {
        profile: "emuEe",
        sources: [{
          path: "ERB/STALE_RESTORE_RESPONSE.ERB",
          layer: 0,
          text: "@SYSTEM_TITLE\nINPUT\nRETURN\n",
        }],
      };
      try {
        await runtime.load(bundle);
        await runtime.start();
        const oldSnapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const oldTransaction = await api.prepareRuntimeRestore(runtime, oldSnapshot);
        await api.commitRuntimeRestore(oldTransaction);
        const oldOperation = type === "restoreFinalize"
          ? api.finalizeRuntimeRestore(oldTransaction, () => { publications++; })
          : api.abortRuntimeRestore(oldTransaction);
        await waitFor(() => Boolean(release));
        await runtime.load(bundle);
        await runtime.start();
        const newSnapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const newTransaction = await api.prepareRuntimeRestore(runtime, newSnapshot);
        release();
        await oldOperation;
        if (publications !== 0) throw new Error("stale restore published its UI callback");
        await api.abortRuntimeRestore(newTransaction);
        return {
          oldPhase: oldTransaction.phase,
          state: api.runtimeState(runtime),
        };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const finalizeBoundary = async () => {
      let abortRequests = 0;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === "restoreAbort") abortRequests += 1;
        }
        return postMessage.call(this, message, transfer);
      };
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/FINALIZE_BOUNDARY.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        await api.configureRuntimeDebugger(runtime, [{
          id: 1,
          source: 0,
          line: 2,
          condition: null,
          enabled: true,
        }]);
        const snapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const transaction = await api.prepareRuntimeRestore(runtime, snapshot);
        await api.commitRuntimeRestore(transaction);
        let error = "";
        try {
          await api.finalizeRuntimeRestore(transaction, () => {
            throw new Error("post-finalize publication failed");
          });
        } catch (caught) {
          error = caught instanceof Error ? caught.message : String(caught);
        }
        return { error, phase: transaction.phase, abortRequests, state: api.runtimeState(runtime) };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const publicApiRestoreGuard = async () => {
      const runtime = api.createRuntimeController();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/PUBLIC_RESTORE_GUARD.ERB", layer: 0, text: "@SYSTEM_TITLE\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        const snapshot = await api.snapshotRuntimeForQuickSave(runtime);
        const transaction = await api.prepareRuntimeRestore(runtime, snapshot);
        const errors = {};
        const attempt = async (name, operation) => {
          try {
            await operation();
          } catch (error) {
            errors[name] = error instanceof Error ? error.message : String(error);
          }
        };
        await attempt("evaluate", () => api.evaluateRuntimeExpression(runtime, "1"));
        await attempt("inspect", () => runtime.inspect());
        await attempt("snapshot", () => api.snapshotRuntimeForQuickSave(runtime));
        await attempt("debugger", () => api.configureRuntimeDebugger(runtime, []));
        await attempt("debugCommand", () => api.commandRuntimeDebugger(runtime, "pause"));
        await attempt("hostVariables", () => api.syncRuntimeHostVariables(runtime));
        await api.abortRuntimeRestore(transaction);
        return { errors, state: api.runtimeState(runtime) };
      } finally {
        await runtime.dispose();
      }
    };
    const staleMutationReads = async () => {
      let release;
      let target;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) {
          const request = api.decodePacket(new Uint8Array(message.packet)).request;
          if (request.type === target && !release) {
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
      const runtime = api.createRuntimeController();
      const errorOf = async (pending) => {
        try {
          await pending;
          return "";
        } catch (error) {
          return error instanceof Error ? error.message : String(error);
        }
      };
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "ERB/STALE_MUTATION_READS.ERB", layer: 0, text: "@SYSTEM_TITLE\nA = 1\nINPUT\nRETURN\n" }],
        });
        await runtime.start();

        target = "snapshot";
        const snapshot = api.snapshotRuntime(runtime);
        await waitFor(() => Boolean(release));
        await api.mutateRuntimeVariables(runtime, [["A", { type: "int", value: 2 }]]);
        release();
        const snapshotError = await errorOf(snapshot);

        target = "inspect";
        release = undefined;
        const inspection = runtime.inspect();
        await waitFor(() => Boolean(release));
        await api.mutateRuntimeVariables(runtime, [["A", { type: "int", value: 3 }]]);
        release();
        const inspectionError = await errorOf(inspection);
        const value = (await runtime.inspect()).variables.get("A");
        return { snapshotError, inspectionError, value };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    const quitGuards = async () => {
      const events = [];
      let requests = 0;
      const postMessage = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, transfer) {
        if (message?.packet instanceof ArrayBuffer) requests += 1;
        return postMessage.call(this, message, transfer);
      };
      const runtime = api.createRuntimeController({ onEvent: (event) => events.push(event) });
      const errorOf = async (operation) => {
        try {
          await operation();
          return "";
        } catch (error) {
          return error instanceof Error ? error.message : String(error);
        }
      };
      try {
        const bundle = {
          profile: "emuEe",
          sources: [{
            path: "ERB/QUIT_GUARDS.ERB",
            layer: 0,
            text: "@SYSTEM_TITLE\nPRINTL ready\nINPUT\nQUIT\nPRINTL unreachable\nRETURN\n",
          }],
        };
        await runtime.load(bundle);
        await runtime.start();
        const snapshot = await api.snapshotRuntime(runtime);
        const rollback = api.prepareRuntimeReplayRollback(runtime, snapshot, () => true);
        await api.restoreRuntime(runtime, snapshot);
        await runtime.submitInput("0");
        const afterQuit = requests;
        const errors = await Promise.all([
          errorOf(() => runtime.submitInput("0")),
          errorOf(() => api.hotReloadRuntime(runtime, bundle)),
          errorOf(() => api.snapshotRuntime(runtime)),
          errorOf(() => api.snapshotRuntimeForQuickSave(runtime)),
          errorOf(() => api.restoreRuntime(runtime, snapshot)),
          errorOf(() => api.prepareRuntimeRestore(runtime, snapshot)),
          errorOf(() => api.mutateRuntimeVariables(runtime, [["A", { type: "int", value: 1 }]])),
          errorOf(() => api.evaluateRuntimeExpression(runtime, "1 + 1")),
          errorOf(() => api.commandRuntimeDebugger(runtime, "pause")),
        ]);
        const stateAtQuit = api.runtimeState(runtime);
        const eventsAtQuit = events.map((event) => event.type);
        const quit = events.find((event) => event.type === "quit");
        const afterRejectedRequests = requests;
        await rollback();
        const rollbackState = api.runtimeState(runtime);
        const rollbackReuse = await errorOf(rollback);
        return {
          state: stateAtQuit,
          events: eventsAtQuit,
          quit,
          errors,
          requests: [afterQuit, afterRejectedRequests],
          rollbackState,
          rollbackReuse,
        };
      } finally {
        Worker.prototype.postMessage = postMessage;
        await runtime.dispose();
      }
    };
    return {
      inputs: await delayedInputs(),
      primitiveBeforeSubmit: await primitiveBeforeSubmit(),
      writes: await delayedMutation(),
      lifecycle: await lifecycleOrdering(),
      staleDebug: await staleDebugReply(),
      staleDebugErrors: await staleDebugErrors(),
      concurrentDebug: await concurrentDebugCommands(),
      observers: await observerIsolation(),
      synchronousObserverInput: await synchronousObserverInput(),
      readOnlyHostDisposal: await readOnlyHostDisposal(),
      stalledReadOnlyHostDisposal: await stalledReadOnlyHostDisposal(),
      hostObserver: await hostObserverIsolation(),
      graphicsSave: await cancelledGraphicsSave(),
      staleMedia: await staleMediaMutations(),
      compileProgress: await compileProgressIsolation(),
      timeoutFault: await timeoutFault(),
      deadWorkerWhileInput: await deadWorkerWhileInput(),
      pausedTimedInput: await pausedTimedInput(),
      pausedRestore: await pausedRestore(),
      delayedRunPause: await delayedRunPause(),
      pausedRestoreAbort: await pausedRestoreAbort(),
      pauseResumeReplacement: await pauseResumeReplacement(),
      pausedHotReload: await pausedHotReload(),
      restoreFailurePauseCleanup: await restoreFailurePauseCleanup(),
      hostWaitAborted: await abortedHostWait(),
      invalidStreamedSource: await invalidStreamedSource(),
      restoredTimeoutRemaining: await restoredTimeoutRemaining(),
      clampedTimeoutRemaining: await clampedTimeoutRemaining(),
      staleSnapshot: await staleSnapshot(),
      staleEvaluationReload: await staleEvaluationReload(),
      quickSnapshotTimeout: await quickSnapshotTimeout(),
      quickSnapshotInputChange: await quickSnapshotInputChange(),
      quickSnapshotReloadRace: await quickSnapshotReloadRace(),
      transactionalRestore: await transactionalRestore(),
      stalePrepareReplacement: await stalePrepareReplacement(),
      staleFinalizeResponse: await staleRestoreResponseReplacement("restoreFinalize"),
      staleAbortResponse: await staleRestoreResponseReplacement("restoreAbort"),
      finalizeBoundary: await finalizeBoundary(),
      publicApiRestoreGuard: await publicApiRestoreGuard(),
      staleMutationReads: await staleMutationReads(),
      quitGuards: await quitGuards(),
    };
  });
  const cancelledCacheLoad = await page.evaluate(async () => {
    const api = BreraControllerLifecycleTest;
    const originalDigest = crypto.subtle.digest.bind(crypto.subtle);
    let digestStarted;
    const started = new Promise((resolve) => { digestStarted = resolve; });
    let release;
    const held = new Promise((resolve) => { release = resolve; });
    Object.defineProperty(crypto.subtle, "digest", {
      configurable: true,
      value(algorithm, data) {
        digestStarted();
        return held.then(() => originalDigest(algorithm, data));
      },
    });
    const runtime = new api.RuntimeSession();
    const bundle = {
      profile: "emuEe",
      sources: [{
        path: "ERB/CANCELLED_CACHE_LOAD.ERB",
        layer: 0,
        text: "@SYSTEM_TITLE\nPRINTL cache cancellation\nRETURN\n",
      }],
    };
    try {
      // Keep worker startup outside the cancellation deadline.
      await runtime.prepareProject(bundle);
      const loading = runtime.load(bundle);
      await Promise.race([
        started,
        new Promise((_, reject) => setTimeout(() => reject(new Error("cache digest was not delayed")), 5_000)),
      ]);
      const stopping = runtime.stop();
      const stoppedBeforeDigestRelease = await Promise.race([
        stopping.then(() => true, () => false),
        new Promise((resolve) => setTimeout(() => resolve(false), 1_000)),
      ]);
      release();
      await Promise.all([loading, stopping]);
      return { state: api.runtimeState(runtime), stoppedBeforeDigestRelease };
    } finally {
      release();
      Object.defineProperty(crypto.subtle, "digest", { configurable: true, value: originalDigest });
      await runtime.dispose();
    }
  });
  assert.deepEqual(cancelledCacheLoad, { state: "idle", stoppedBeforeDigestRelease: true });
  assert.deepEqual(result, {
    inputs: {
      value: { events: ["outputBatch", "needInput"], value: "resolved", state: "idle" },
      primitive: { events: ["outputBatch", "needInput"], value: false, state: "idle" },
    },
    primitiveBeforeSubmit: {
      buffered: {
        afterInitial: { initial: false, callbackCalls: 0, requests: 0 },
        whileBlocked: { callbackCalls: 1, requests: 0, state: "waitingInput" },
        finalRequests: 1,
      },
      staleStage: { initial: false, callbackCalls: 1, replacement: true, requests: 1, state: "halted" },
      staleLifecycle: { initial: false, callbackCalls: 1, requests: 0, state: "idle" },
      guards: {
        rejected: false,
        afterRejected: { state: "waitingInput", requests: 0 },
        bypassed: true,
        requests: 1,
      },
    },
    writes: 0,
    lifecycle: { afterStop: "waitingInput", afterRestore: "waitingInput" },
    staleDebug: "idle",
    staleDebugErrors: {
      stop: "idle",
      load: "ready",
      dispose: "disposed",
    },
    concurrentDebug: {
      stepError: "[E_DEBUG_STATE] step requires a paused runtime",
      state: "halted",
    },
    observers: {
      waiting: "waitingInput",
      events: ["outputBatch", "needInput", "halt"],
    },
    synchronousObserverInput: {
      state: "waitingInput",
      error: "",
      finalState: "halted",
    },
    readOnlyHostDisposal: {
      pending: true,
      hostDisposed: true,
      completedAfterDispose: false,
    },
    stalledReadOnlyHostDisposal: {
      error: "runtime host operation did not stop within 20 ms",
      hostDisposed: false,
    },
    hostObserver: "waitingInput",
    graphicsSave: { aborted: true, state: "idle" },
    staleMedia: {
      "stop:audio": { aborts: 1, commits: 0 },
      "stop:background": { aborts: 1, commits: 0 },
      "stop:graphics": { aborts: 1, commits: 0 },
      "load:audio": { aborts: 1, commits: 0 },
      "load:background": { aborts: 1, commits: 0 },
      "load:graphics": { aborts: 1, commits: 0 },
      "restore:audio": { aborts: 1, commits: 0 },
      "restore:background": { aborts: 1, commits: 0 },
      "restore:graphics": { aborts: 1, commits: 0 },
    },
    compileProgress: { observed: true, state: "waitingInput" },
    timeoutFault: {
      state: "faulted",
      faults: 1,
      code: "E_RUNTIME_TRANSPORT",
      message: "forced timeout failure",
    },
    deadWorkerWhileInput: {
      state: "faulted",
      events: ["outputBatch", "needInput", "fault"],
    },
    pausedTimedInput: {
      held: "waitingInput",
      stillHeld: "waitingInput",
      resumedMs: result.pausedTimedInput.resumedMs,
    },
    pausedRestore: {
      held: "waitingInput",
      resumedMs: result.pausedRestore.resumedMs,
    },
    delayedRunPause: {
      held: result.delayedRunPause.held,
      stillHeld: result.delayedRunPause.stillHeld,
      after: result.delayedRunPause.after,
    },
    pausedRestoreAbort: {
      held: "waitingInput",
      resumedMs: result.pausedRestoreAbort.resumedMs,
    },
    pauseResumeReplacement: {
      held: "waitingInput",
      final: "halted",
    },
    pausedHotReload: {
      held: "waitingInput",
      resumedMs: result.pausedHotReload.resumedMs,
    },
    restoreFailurePauseCleanup: {
      commit: { state: "faulted", error: result.restoreFailurePauseCleanup.commit.error },
      finalize: { state: "faulted", error: result.restoreFailurePauseCleanup.finalize.error },
    },
    hostWaitAborted: true,
    invalidStreamedSource: {
      error: "streamed compile sources must be strings",
      state: "ready",
    },
    restoredTimeoutRemaining: result.restoredTimeoutRemaining,
    clampedTimeoutRemaining: result.clampedTimeoutRemaining,
    staleSnapshot: "runtime changed while snapshot was pending",
    staleEvaluationReload: {
      error: "runtime changed while evaluation was pending",
      state: "reloading",
      current: { type: "int", value: 3 },
    },
    quickSnapshotTimeout: "ok",
    quickSnapshotInputChange: {
      timeout: result.quickSnapshotInputChange.timeout,
      oldError: "runtime changed while snapshot was pending",
    },
    quickSnapshotReloadRace: {
      timeout: result.quickSnapshotReloadRace.timeout,
      oldError: "runtime changed while snapshot was pending",
    },
    transactionalRestore: {
      state: "waitingInput",
      staleError: "restore transaction id does not match",
    },
    stalePrepareReplacement: {
      oldError: "runtime changed while restore was pending",
      state: "waitingInput",
    },
    staleFinalizeResponse: {
      oldPhase: "finalized",
      state: "waitingInput",
    },
    staleAbortResponse: {
      oldPhase: "aborted",
      state: "waitingInput",
    },
    finalizeBoundary: {
      error: "post-finalize publication failed",
      phase: "finalized",
      abortRequests: 0,
      state: "faulted",
    },
    publicApiRestoreGuard: {
      errors: {
        evaluate: "runtime evaluation is unavailable during restore",
        inspect: "runtime inspection is unavailable during reload",
        snapshot: "quick snapshot requires a stable runtime, got reloading",
        debugger: "runtime debugger is unavailable during restore",
        debugCommand: "runtime debugger is unavailable during restore",
        hostVariables: "host variables are unavailable during restore",
      },
      state: "waitingInput",
    },
    staleMutationReads: {
      snapshotError: "runtime changed while snapshot was pending",
      inspectionError: "runtime changed while inspection was pending",
      value: { type: "int", value: 3 },
    },
    quitGuards: {
      state: "exiting",
      events: ["outputBatch", "outputBatch", "needInput", "needInput", "quit"],
      quit: { type: "quit", restart: false, confirm: true },
      errors: [
        "runtime is not waiting for input",
        "hot reload is unavailable after a quit request",
        "runtime snapshot is unavailable after a quit request",
        "quick snapshot requires a stable runtime, got exiting",
        "runtime restore is unavailable after a quit request",
        "runtime restore is unavailable after a quit request",
        "variable mutation is unavailable after a quit request",
        "runtime evaluation is unavailable after a quit request",
        "debugger command is unavailable after a quit request",
      ],
      requests: result.quitGuards.requests,
      rollbackState: "waitingInput",
      rollbackReuse: "replay rollback is already consumed",
    },
  });
  assert.equal(result.quitGuards.requests[0], result.quitGuards.requests[1], "terminal operations must not send more worker requests");
  assert.ok(
    result.quickSnapshotInputChange.timeout > 500,
    `new input generation timeout was contaminated by the old snapshot: ${result.quickSnapshotInputChange.timeout}`,
  );
  assert.ok(
    result.quickSnapshotReloadRace.timeout > 500,
    `reload lost the held quick snapshot timeout: ${result.quickSnapshotReloadRace.timeout}`,
  );
  assert.ok(
    result.restoredTimeoutRemaining >= 150 && result.restoredTimeoutRemaining < 420,
    `restored timeout should preserve its remaining duration, got ${result.restoredTimeoutRemaining}`,
  );
  assert.ok(
    result.clampedTimeoutRemaining >= 100 && result.clampedTimeoutRemaining < 600,
    `restored timeout should clamp to the VM duration, got ${result.clampedTimeoutRemaining}`,
  );
  assert.ok(
    result.pausedTimedInput.resumedMs >= 100 && result.pausedTimedInput.resumedMs < 500,
    `selection pause should preserve the remaining input timeout, got ${result.pausedTimedInput.resumedMs}`,
  );
  assert.ok(
    result.pausedRestore.resumedMs >= 50 && result.pausedRestore.resumedMs < 500,
    `restore during selection pause should preserve the remaining input timeout, got ${result.pausedRestore.resumedMs}`,
  );
  assert.ok(
    result.pausedRestoreAbort.resumedMs >= 50 && result.pausedRestoreAbort.resumedMs < 500,
    `aborted restore during selection pause should preserve the remaining input timeout, got ${result.pausedRestoreAbort.resumedMs}`,
  );
  assert.ok(
    result.pausedHotReload.resumedMs >= 50 && result.pausedHotReload.resumedMs < 500,
    `hot reload during selection pause should preserve the remaining input timeout, got ${result.pausedHotReload.resumedMs}`,
  );
  const sourceTransactions = await page.evaluate(async () => {
    const api = BreraControllerLifecycleTest;
    const results = [];
    for (const fails of [false, true]) {
      let waits = 0;
      let releaseWrite;
      let writing;
      const writeStarted = new Promise((resolve) => { writing = resolve; });
      const controller = new AbortController();
      const runtime = api.createRuntimeController({ onEvent(event) {
        if (event.type === "needInput") waits++;
      } });
      let selection;
      const text = (value) => `#DIM VALUE\n@SYSTEM_TITLE\nTINPUT 120, 0\nVALUE = ${value}\nINPUT\nRETURN\n`;
      const previous = { profile: "emuEe", sources: [{ path: "SOURCE_TRANSACTION.ERB", layer: 0, text: text(1) }] };
      const value = async () => Number((await api.evaluateRuntimeExpression(runtime, "VALUE")).value);
      try {
        await runtime.load(previous);
        await runtime.start();
        const operation = api.executeSourceOperation({
          runtime, bundle: previous, rawSources: previous.sources,
          workspace: { raw: previous.sources, targets: [], build: (raw) => ({ ...previous, sources: raw }) },
          rawMode: true, rawOnly: false, sourceIndex: 0, memorySourceIndex: 0,
          editedText: text(99), temporaryEdits: new Map(), debugMode: undefined,
          signal: controller.signal, isOwner: () => true, isCurrent: () => true,
          target: { label: "memory writer", writable: true, write: () => new Promise((resolve, reject) => {
            releaseWrite = () => fails ? reject(new Error("write failed")) : resolve();
            controller.signal.addEventListener("abort", () => reject(controller.signal.reason), { once: true });
            writing();
          }) },
        }).then(() => "saved", (error) => error.message);
        await Promise.race([
          writeStarted,
          operation.then((outcome) => { throw new Error(`source write did not start: ${outcome}`); }),
          new Promise((_, reject) => setTimeout(() => reject(new Error("source write start timed out")), 5_000)),
        ]);
        await new Promise((resolve) => setTimeout(resolve, 180));
        const duringWrite = await value();
        selection = api.pauseRuntimeForSelection(runtime);
        await selection.ready;
        releaseWrite();
        const outcome = await operation;
        await new Promise((resolve) => setTimeout(resolve, 180));
        const duringSelection = await value();
        await selection.resume();
        const deadline = performance.now() + 2_000;
        while (waits < 2 && performance.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 0));
        if (waits !== 2) throw new Error("input timer did not resume after source save");
        results.push({ outcome, duringWrite, duringSelection, final: await value() });
      } finally {
        controller.abort();
        await selection?.resume();
        await runtime.dispose();
      }
    }
    return results;
  });
  assert.deepEqual(sourceTransactions, [
    { outcome: "saved", duringWrite: 0, duringSelection: 0, final: 99 },
    { outcome: "write failed", duringWrite: 0, duringSelection: 0, final: 1 },
  ]);

  const compileBoundaries = await page.evaluate(async () => {
    const api = BreraControllerLifecycleTest;
    const results = [];
    for (const [mode, method] of [
      ["load", "prepareCompileCandidate"],
      ["load", "requestCompileCandidate"],
      ["reload", "prepareCompileCandidate"],
      ["reload", "requestCompileCandidate"],
    ]) {
      let reports = 0;
      let stopping;
      let requests = 0;
      const runtime = new api.RuntimeSession({ onLoadReport: () => { reports++; } });
      const tag = `${mode}-${method}-${crypto.randomUUID()}`;
      const bundle = (label) => ({
        profile: "emuEe",
        sources: [{ path: "BOUNDARY.ERB", text: `@SYSTEM_TITLE\n; ${label} ${tag}\nRETURN\n`, layer: 0 }],
      });
      try {
        if (mode === "reload") {
          await runtime.load(bundle("original"));
          await runtime.start();
          reports = 0;
        }
        const original = runtime[method];
        runtime[method] = async function (...args) {
          const value = await original.apply(this, args);
          queueMicrotask(() => { stopping = runtime.stop(); });
          return value;
        };
        if (method === "prepareCompileCandidate") {
          const request = runtime.requestCompileCandidate;
          runtime.requestCompileCandidate = function (...args) {
            requests++;
            return request.apply(this, args);
          };
        }
        if (mode === "reload") await api.hotReloadRuntime(runtime, bundle("changed"));
        else await runtime.load(bundle("original"));
        if (!stopping) throw new Error(`compile boundary was not reached: ${method}`);
        await stopping;
        results.push({ mode, method, state: api.runtimeState(runtime), reports, requests });
      } finally { await runtime.dispose(); }
    }
    return results;
  });
  assert.deepEqual(compileBoundaries, [
    { mode: "load", method: "prepareCompileCandidate", state: "idle", reports: 0, requests: 0 },
    { mode: "load", method: "requestCompileCandidate", state: "idle", reports: 0, requests: 0 },
    { mode: "reload", method: "prepareCompileCandidate", state: "idle", reports: 0, requests: 0 },
    { mode: "reload", method: "requestCompileCandidate", state: "idle", reports: 0, requests: 0 },
  ]);
  const supersededRestores = await page.evaluate(async () => {
    const api = BreraControllerLifecycleTest;
    const results = [];
    for (const committed of [false, true]) {
      const runtime = new api.RuntimeSession();
      try {
        await runtime.load({
          profile: "emuEe",
          sources: [{ path: "RESTORE_RESET.ERB", layer: 0, text: "@SYSTEM_TITLE\nA = 1\nINPUT\nRETURN\n" }],
        });
        await runtime.start();
        const snapshot = await api.snapshotRuntime(runtime);
        await api.mutateRuntimeVariables(runtime, [["A", { type: "int", value: 2 }]]);
        const transaction = await api.prepareRuntimeRestore(runtime, snapshot);
        if (committed) await api.commitRuntimeRestore(transaction);
        let loadError = "";
        try {
          await runtime.load({
            profile: "emuEe",
            sources: [{ path: "INVALID_RESET.ERB", layer: 0, text: "#DIM BROKEN, -1\n@SYSTEM_TITLE\nRETURN\n" }],
          });
        } catch (error) { loadError = String(error); }
        const value = await api.evaluateRuntimeExpression(runtime, "A");
        const prepared = await runtime.request({ type: "restorePrepare", data: api.decodePacket(snapshot).runtime });
        if (prepared.type === "restorePrepared") {
          await runtime.request({ type: "restoreAbort", transactionId: prepared.transactionId });
        }
        results.push({ committed, failed: loadError.includes("E_DECLARATION_DIMENSION"), value: String(value.value), response: prepared.type });
      } finally { await runtime.dispose(); }
    }
    return results;
  });
  assert.deepEqual(supersededRestores, [
    { committed: false, failed: true, value: "2", response: "restorePrepared" },
    { committed: true, failed: true, value: "2", response: "restorePrepared" },
  ]);
} finally {
  await browser.close();
}

console.log("controller lifecycle browser ok");
