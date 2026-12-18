import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/editor-state-test.mjs";
await build({
  stdin: {
    contents: 'export * from "./web/runtime/editor-state.ts"; export { indexSourceIdentities } from "./web/runtime/editor-source-identity.ts"; export { RuntimeEditor } from "./web/runtime/editor.ts"; export { coordinateSessionOperation } from "./web/runtime/session-operations.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
  plugins: [{
    name: "debugger-controller",
    setup(plugin) {
      plugin.onResolve({ filter: /[\\/]controller\.js$/ }, () => ({ path: "controller", namespace: "stub" }));
      plugin.onLoad({ filter: /.*/, namespace: "stub" }, () => ({
        contents: 'export * from "./web/runtime/controller.ts"; export async function configureRuntimeDebugger(runtime, breakpoints) { runtime.configured.push(breakpoints); return []; }',
        resolveDir: process.cwd(),
      }));
    },
  }],
});

const { EditorDebugState, EditorDraftState, RuntimeEditor, coordinateSessionOperation, indexSourceIdentities } = await import(
  pathToFileURL(process.cwd() + "/" + outfile).href + "?" + Date.now(),
);

const sourceIndex = indexSourceIdentities([
  { path: "ERB/A.ERB", layer: 0, text: "one" },
  { path: "ERB/A.ERB", layer: 0, text: "two" },
  { path: "ERB/B.ERB", layer: 0, text: "three" },
]);
assert.equal(sourceIndex.identities[0]?.includes("\\u0000"), false);
assert.equal(sourceIndex.identities[0]?.split("\u0000").at(-1), "1");
assert.equal(sourceIndex.identities[1]?.split("\u0000").at(-1), "2");
assert.equal(sourceIndex.indexByIdentity.get(sourceIndex.identities[1]), 1);

const drafts = new EditorDraftState();
const first = drafts.beginSourceWrite();
const second = drafts.beginSourceWrite();
drafts.finishSourceWrite(first);
assert.equal(drafts.sourceBusy, true);
drafts.finishSourceWrite(second);
assert.equal(drafts.sourceBusy, false);
const blockedWrite = drafts.beginSourceWrite();
drafts.abortSourceWrite();
assert.equal(drafts.sourceBusy, true);
drafts.finishSourceWrite(blockedWrite);
assert.equal(drafts.sourceBusy, false);

const order = [];
const session = {};
const blocked = Promise.withResolvers();
const pending = [
  coordinateSessionOperation(session, async () => {
    await blocked.promise;
    order.push("first");
  }),
  coordinateSessionOperation(session, async () => {
    order.push("second");
  }),
];
await coordinateSessionOperation({}, async () => { order.push("replacement"); });
assert.deepEqual(order, ["replacement"]);
blocked.resolve();
await Promise.all(pending);
assert.deepEqual(order, ["replacement", "first", "second"]);

const debug = new EditorDebugState();
debug.toggleBreakpoint(2, 3);
assert.equal(debug.breakpoints.length, 1);
const applied = await debug.syncBreakpoints(async (breakpoints) =>
  breakpoints.map(({ id }) => ({ id, resolved: true })),
);
assert.equal(applied, true);
assert.equal(debug.breakpoints[0]?.resolved, true);
assert.equal(debug.addWatch("1 + 1"), true);
assert.equal(debug.addWatch("1 + 1"), false);
debug.setPause({
  type: "debugPause",
  reason: "breakpoint",
  function: "MAIN",
  span: { source: 0, line: 1, column: 1 },
});
await debug.evaluateWatches(async () => ({ type: "int", value: 2n }));
assert.equal(debug.watches.get("1 + 1")?.current, "2");

const watches = new EditorDebugState();
watches.setPause({ type: "debugPause", reason: "breakpoint", function: "MAIN", span: { source: 0, line: 1, column: 1 } });
watches.addWatch("first");
watches.addWatch("second");
await watches.evaluateWatches(async () => ({ type: "int", value: 1n }));
let releaseWatch;
const evaluation = watches.evaluateWatches((expression) => expression === "first"
  ? new Promise((resolve) => { releaseWatch = resolve; })
  : Promise.resolve({ type: "int", value: 2n }));
watches.removeWatch("first");
releaseWatch({ type: "int", value: 2n });
assert.equal(await evaluation, true);
assert.equal(watches.watches.get("second")?.current, "2");

const editor = new RuntimeEditor({
  querySelector: () => null,
  querySelectorAll: () => [],
  addEventListener() {},
});
const runtime = { configured: [] };
const bundle = { profile: "emuEe", sources: [] };
const workspace = { raw: [], targets: [] };
const replay = { cancel() {} };
editor.attach(runtime, bundle, workspace, [], replay);
await editor.restoreDebugger();
assert.equal(runtime.configured.length, 1);
editor.setInteractionBlocked(true);
await editor.restoreDebugger();
await editor.restoreDebugger();
assert.equal(runtime.configured.length, 1);
editor.setInteractionBlocked(false);
await Promise.resolve();
assert.equal(runtime.configured.length, 2);
editor.setInteractionBlocked(false);
assert.equal(runtime.configured.length, 2);
editor.setInteractionBlocked(true);
await editor.restoreDebugger();
editor.detach();
editor.attach(runtime, bundle, workspace, [], replay);
editor.setInteractionBlocked(true);
editor.setInteractionBlocked(false);
await Promise.resolve();
assert.equal(runtime.configured.length, 2);

console.log("editor state ok");
