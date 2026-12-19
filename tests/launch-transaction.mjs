import assert from "node:assert/strict";
import { build } from "esbuild";
import { readFile } from "node:fs/promises";
import { runInNewContext } from "node:vm";
import ts from "typescript";

const { outputFiles } = await build({
  stdin: {
    contents: 'export {createLaunchTransaction} from "./web/runtime/launch-transaction.ts"; export {SelectionOperation,ProjectSelectionLease} from "./web/runtime/selection-operation.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true, write: false, format: "esm", platform: "node",
  plugins: [{ name: "pause-fixture", setup(builder) {
    builder.onResolve({ filter: /controller\.js$/ }, () => ({ path: "pause", namespace: "fixture" }));
    builder.onLoad({ filter: /.*/, namespace: "fixture" }, () => ({ contents: "export function pauseRuntimeForSelection(owner) { owner.pauses++; return {ready:Promise.resolve(),async resume(){owner.resumes++}} }" }));
  } }],
});
const { createLaunchTransaction, SelectionOperation, ProjectSelectionLease } = await import(
  `data:text/javascript;base64,${Buffer.from(outputFiles[0].text).toString("base64")}`,
);

const owner = { pauses: 0, resumes: 0 };
const first = new ProjectSelectionLease(1, owner, null);
first.cancel();
const second = new ProjectSelectionLease(2, owner, first);
assert.equal(owner.pauses, 1);
assert.equal(first.takePause(owner), null);
await second.ready;
await second.takePause(owner).resume();
assert.equal(owner.resumes, 1);
assert.equal(second.takePause(owner), null);

const operation = new SelectionOperation(3);
let rejectLate;
const pending = operation.wait(new Promise((_, reject) => { rejectLate = reject; }));
operation.cancel();
await assert.rejects(pending, { name: "AbortError" });
rejectLate(new Error("late provider failure"));

let current = true, disposals = 0;
const controller = new AbortController();
const transaction = createLaunchTransaction({
  signal: controller.signal, isCurrent: () => current, dispose: async () => { disposals++; },
});
assert.equal(await transaction.wait(Promise.resolve(7)), 7);
current = false;
await assert.rejects(transaction.wait(Promise.resolve(8)), { name: "AbortError" });
await Promise.all([transaction.abort(), transaction.abort()]);
assert.equal(disposals, 1);
current = true;
assert.throws(() => transaction.commit(), { name: "AbortError" });

const committed = createLaunchTransaction({
  signal: controller.signal, isCurrent: () => true, dispose: async () => { disposals++; },
});
committed.commit();
controller.abort();
await committed.abort();
assert.equal(disposals, 1, "completed selection must not dispose its active runtime");

let attempts = 0;
const retry = createLaunchTransaction({
  signal: new AbortController().signal, isCurrent: () => true,
  dispose: async () => { if (++attempts === 1) throw new Error("temporary cleanup failure"); },
});
await assert.rejects(retry.abort(), /temporary cleanup failure/);
await retry.abort();
assert.equal(attempts, 2);

const entry = ts.createSourceFile("index.ts", await readFile("web/runtime/index.ts", "utf8"), ts.ScriptTarget.Latest, true);
const lifecycle = entry.statements.filter(node => ts.isFunctionDeclaration(node) &&
  ["setProjectLoading", "resetActiveRuntime"].includes(node.name?.text));
assert.equal(lifecycle.length, 2);
const lifecycleCode = ts.transpileModule(lifecycle.map(node => node.getText(entry)).join("\n"), {}).outputText;
const classes = new Set(["loading", "running"]);
const attrs = new Map([["aria-busy", "true"]]);
let rollingInvalidations = 0;
const state = {
  activeGame: { runtime: {}, runtimeEpoch: 1 }, launchEpoch: 2, loadingEpoch: 2,
  runtimeExit: null,
  projectSwitcherPause: null,
  loadingRuntime: null, loadingFinishFrame: 9,
  extensionPendingReselect: true,
  app: { classList: {
    contains: name => classes.has(name),
    add: name => classes.add(name), remove: name => classes.delete(name),
    toggle(name, enabled) { if (enabled) classes.add(name); else classes.delete(name); },
  }, setAttribute: (name, value) => attrs.set(name, value) },
  inputForm: { hidden: false }, playfield: { hidden: false }, projectSelect: { hidden: true },
  recentSelections: { setLoading: () => {} }, quickUi: { updateButtons: () => {} },
  editor: { detach: () => {} }, cancelAnimationFrame: () => {},
  invalidateRollingPreparation: () => { rollingInvalidations++; },
  clearInputPresentation: () => {}, clearReplayIdentity: () => {}, stopHotReloadWatch: () => {},
  updateExtensionLabel: () => {}, updateInputAvailability: () => {},
  selectExtension: {}, applyExtensionUrl: {}, clearExtension: {}, extensionUrl: {},
  extensionSources: [], extensionManifests: [], extensionUrlMode: {},
  manageSelected: {}, installedExtensions: {}, reviewExtensions: {}, lastReportButton: {},
};
runInNewContext(lifecycleCode + "\nresetActiveRuntime({}, 1);", state);
assert.equal(rollingInvalidations, 0, "stale owners must not cancel the active rolling preparation");
runInNewContext(lifecycleCode + "\nresetActiveRuntime(activeGame.runtime, 1); setProjectLoading(false, 1);", state);
assert.equal(rollingInvalidations, 1, "detaching the active runtime must cancel its rolling preparation");
assert.equal(state.activeGame, null, "old runtime must still be detached");
assert.equal(state.loadingEpoch, 2, "old cleanup must preserve the new loading owner");
assert.equal(state.loadingFinishFrame, 9, "old cleanup must preserve the new pending frame");
assert.equal(attrs.get("aria-busy"), "true");
assert.equal(classes.has("loading"), true);
assert.equal(classes.has("running"), true);
assert.equal(state.projectSelect.hidden, true);
assert.equal(state.playfield.hidden, false);
assert.equal(state.inputForm.hidden, false);
runInNewContext(lifecycleCode + "\nsetProjectLoading(false, loadingEpoch);", state);
assert.equal(state.loadingEpoch, 0, "explicit cancellation can clear the current loading owner");
assert.equal(classes.has("loading"), false);
assert.equal(attrs.get("aria-busy"), "false");
console.log("launch transaction ok");
