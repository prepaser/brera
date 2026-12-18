import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/editor-source-operation-test.mjs";
await build({
  stdin: {
    contents: 'export { executeSourceOperation } from "./web/runtime/editor-source-operation.ts"; export { sourceTarget } from "./web/runtime/source-persistence.ts";',
    resolveDir: process.cwd(),
    sourcefile: "editor-source-operation-test.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
  plugins: [{
    name: "controller-stub",
    setup(plugin) {
      plugin.onResolve({ filter: /[\/]controller\.js$/ }, () => ({ path: "controller-stub", namespace: "stub" }));
      plugin.onLoad({ filter: /.*/, namespace: "stub" }, () => ({
        contents: "export function pauseRuntimeForSelection(runtime) { runtime.pauses = (runtime.pauses ?? 0) + 1; return { readyOrHost: Promise.resolve('ready'), async resume() {} }; } export async function beginRuntimeReload(runtime) { return runtime; } export async function finalizeRuntimeReload(runtime) { runtime.reloads.push('finalize'); if (runtime.finalizeError) throw new Error('finalize failed'); } export async function abortRuntimeReload(runtime) { runtime.reloads.push('abort'); if (runtime.rollbackError) throw new Error('rollback failed'); } export function failRuntimeReloadRollback(runtime) { runtime.reloads.push('fault'); } export async function hotReloadRuntime(runtime, bundle) { runtime.reloads.push(bundle.sources[0].text); if (runtime.invalidate && bundle.sources[0].text === 'stale') runtime.invalidate(); return []; } export function orderRuntimeSources(sources) { return [...sources]; }",
        loader: "js",
      }));
    },
  }],
});

const { executeSourceOperation, sourceTarget } = await import(
  pathToFileURL(process.cwd() + "/" + outfile).href + "?" + Date.now(),
);
const runtime = { reloads: [] };
const controller = new AbortController();
const previous = { profile: "emuEe", sources: [{ path: "ERB/EDIT.ERB", layer: 0, text: "old" }] };
const target = {
  label: "test",
  writable: true,
  async write() {
    controller.abort();
    throw new Error("write aborted");
  },
};

await assert.rejects(
  executeSourceOperation({
    runtime,
    previous,
    bundle: previous,
    workspace: {
      raw: previous.sources,
      targets: [target],
      build: (raw) => ({ profile: "emuEe", sources: raw }),
    },
    rawSources: [{ ...previous.sources[0] }],
    rawMode: true,
    rawOnly: true,
    sourceIndex: 0,
    memorySourceIndex: -1,
    editedText: "new",
    temporaryEdits: new Map(),
    target,
    debugMode: undefined,
    signal: controller.signal,
    isOwner: () => true,
    isCurrent: () => true,
  }),
  /write aborted/,
);
assert.deepEqual(runtime.reloads, ["new", "abort"]);

const committedRuntime = { reloads: [] };
const committedController = new AbortController();
const committedTarget = {
  label: "committed",
  writable: true,
  async write() {
    committedController.abort();
    return { committed: true };
  },
};
const committed = await executeSourceOperation({
  runtime: committedRuntime,
  previous,
  bundle: previous,
  workspace: {
    raw: previous.sources,
    targets: [committedTarget],
    build: (raw) => ({ profile: "emuEe", sources: raw }),
  },
  rawSources: [{ ...previous.sources[0] }],
  rawMode: true,
  rawOnly: true,
  sourceIndex: 0,
  memorySourceIndex: -1,
  editedText: "committed",
  temporaryEdits: new Map(),
  target: committedTarget,
  debugMode: undefined,
  signal: committedController.signal,
  isOwner: () => true,
  isCurrent: () => true,
});
assert.equal(committed.stale, false);
assert.equal(committed.committed, true);
assert.deepEqual(committedRuntime.reloads, ["committed", "finalize"]);

const acknowledgedRuntime = { reloads: [] };
const encoder = new TextEncoder();
let storedSource = encoder.encode("old");
const acknowledgedTarget = sourceTarget({
  kind: "local",
  identity: "acknowledged-source",
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list() { return []; },
  async readFile() { return storedSource.slice(); },
  async writeFile() { assert.fail("unconditional write"); },
  async writeFileIfUnchanged(_path, data, expected) {
    assert.deepEqual(storedSource, expected);
    storedSource = data.slice();
    throw new Error("lost write response");
  },
  async deleteFile() {},
}, previous.sources[0], "acknowledged");
const acknowledged = await executeSourceOperation({
  runtime: acknowledgedRuntime,
  previous,
  bundle: previous,
  workspace: {
    raw: previous.sources,
    targets: [acknowledgedTarget],
    build: (raw) => ({ profile: "emuEe", sources: raw }),
  },
  rawSources: [{ ...previous.sources[0] }],
  rawMode: true,
  rawOnly: true,
  sourceIndex: 0,
  memorySourceIndex: -1,
  editedText: "acknowledged",
  temporaryEdits: new Map(),
  target: acknowledgedTarget,
  debugMode: undefined,
  signal: new AbortController().signal,
  isOwner: () => true,
  isCurrent: () => true,
});
assert.equal(acknowledged.committed, true);
assert.deepEqual(acknowledgedRuntime.reloads, ["acknowledged", "finalize"]);
assert.equal(new TextDecoder().decode(storedSource), "acknowledged");

const uncertainRuntime = { reloads: [] };
storedSource = encoder.encode("old");
let unavailableAfterWrite = false;
const uncertainTarget = sourceTarget({
  kind: "local",
  identity: "uncertain-source",
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list() { return []; },
  async readFile() {
    if (unavailableAfterWrite) throw new Error("readback unavailable");
    return storedSource.slice();
  },
  async writeFile() { assert.fail("unconditional write"); },
  async writeFileIfUnchanged(_path, data, expected) {
    assert.deepEqual(storedSource, expected);
    storedSource = data.slice();
    unavailableAfterWrite = true;
    return true;
  },
  async deleteFile() {},
}, previous.sources[0], "uncertain");
const uncertainRequest = {
  runtime: uncertainRuntime,
  previous,
  bundle: previous,
  workspace: {
    raw: previous.sources,
    targets: [uncertainTarget],
    build: (raw) => ({ profile: "emuEe", sources: raw }),
  },
  rawSources: [{ ...previous.sources[0] }],
  rawMode: true,
  rawOnly: true,
  sourceIndex: 0,
  memorySourceIndex: -1,
  editedText: "new",
  temporaryEdits: new Map(),
  target: uncertainTarget,
  debugMode: undefined,
  signal: new AbortController().signal,
  isOwner: () => true,
  isCurrent: () => true,
};
await assert.rejects(executeSourceOperation(uncertainRequest), (error) =>
  error.name === "SourceWriteUncertainError" && /readback unavailable/.test(error.message));
assert.deepEqual(uncertainRuntime.reloads, ["new", "abort"]);
assert.equal(new TextDecoder().decode(storedSource), "new");
unavailableAfterWrite = false;
await uncertainTarget.validate();

const staleRuntime = { reloads: [], invalidate: null };
const staleController = new AbortController();
let current = true;
staleRuntime.invalidate = () => { current = false; };
const stale = await executeSourceOperation({
  runtime: staleRuntime,
  previous,
  bundle: previous,
  workspace: null,
  rawSources: [{ ...previous.sources[0] }],
  rawMode: false,
  rawOnly: false,
  sourceIndex: 0,
  memorySourceIndex: 0,
  editedText: "stale",
  temporaryEdits: new Map(),
  target: undefined,
  debugMode: undefined,
  signal: staleController.signal,
  isOwner: () => true,
  isCurrent: () => current,
});
assert.equal(stale.stale, true);
assert.equal(stale.committed, false);
assert.deepEqual(staleRuntime.reloads, ["stale", "abort"]);

const ownerLostRuntime = { reloads: [], invalidate: null };
let owner = true;
ownerLostRuntime.invalidate = () => { owner = false; };
const ownerLost = await executeSourceOperation({
  runtime: ownerLostRuntime,
  previous,
  bundle: previous,
  workspace: null,
  rawSources: [{ ...previous.sources[0] }],
  rawMode: false,
  rawOnly: false,
  sourceIndex: 0,
  memorySourceIndex: 0,
  editedText: "stale",
  temporaryEdits: new Map(),
  target: undefined,
  debugMode: undefined,
  signal: new AbortController().signal,
  isOwner: () => owner,
  isCurrent: () => owner,
});
assert.equal(ownerLost.stale, true);
assert.deepEqual(ownerLostRuntime.reloads, ["stale", "abort"]);

const rollbackFailureRuntime = { reloads: [], invalidate: null, rollbackError: true };
let rollbackCurrent = true;
rollbackFailureRuntime.invalidate = () => { rollbackCurrent = false; };
await assert.rejects(
  executeSourceOperation({
    runtime: rollbackFailureRuntime,
    previous,
    bundle: previous,
    workspace: null,
    rawSources: [{ ...previous.sources[0] }],
    rawMode: false,
    rawOnly: false,
    sourceIndex: 0,
    memorySourceIndex: 0,
    editedText: "stale",
    temporaryEdits: new Map(),
    target: undefined,
    debugMode: undefined,
    signal: new AbortController().signal,
    isOwner: () => true,
    isCurrent: () => rollbackCurrent,
  }),
  (error) => error instanceof AggregateError &&
    error.message.includes("Restart the runtime") &&
    error.errors.some((entry) => /rollback failed/.test(entry.message)),
);
const finalizeFailureRuntime = { reloads: [], finalizeError: true };
await assert.rejects(executeSourceOperation({
  runtime: finalizeFailureRuntime,
  previous,
  bundle: previous,
  workspace: null,
  rawSources: previous.sources,
  rawMode: false,
  rawOnly: false,
  sourceIndex: 0,
  memorySourceIndex: 0,
  editedText: "accepted",
  temporaryEdits: new Map(),
  target: undefined,
  debugMode: undefined,
  signal: new AbortController().signal,
  isOwner: () => true,
  isCurrent: () => true,
}), /finalize failed/);
assert.deepEqual(finalizeFailureRuntime.reloads, ["accepted", "finalize", "fault"]);
const validatingRuntime = { reloads: [] };
const validationController = new AbortController();
await assert.rejects(executeSourceOperation({
  ...uncertainRequest,
  runtime: validatingRuntime,
  rawMode: false,
  workspace: null,
  target: {
    writable: true,
    label: "validation",
    async validate() {
      assert.equal(validatingRuntime.pauses ?? 0, 0);
      validationController.abort();
    },
    async write() { throw new Error("cancelled validation must not write"); },
  },
  signal: validationController.signal,
}), { name: "AbortError" });
assert.deepEqual(validatingRuntime.reloads, []);

console.log("editor source operation ok");
