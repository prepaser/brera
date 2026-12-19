import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-quick-admission-");
try {
  const output = join(directory, "quick.mjs");
  await build({
    stdin: {
      contents: 'export { createQuickUi } from "./web/runtime/quick-ui.ts"; export { encodeQuickContinuation } from "./web/runtime/continuation.ts"; export { ConsoleModel } from "./web/runtime/console-model.ts";',
      resolveDir: process.cwd(),
      sourcefile: "quick-admission-test.ts",
    },
    outfile: output, bundle: true, format: "esm", platform: "node",
    plugins: [{
      name: "controller-mock",
      setup(pluginBuild) {
        pluginBuild.onResolve({ filter: /(?:^|\/)controller\.js$/ }, () => ({ path: "controller.js", namespace: "quick-admission" }));
        pluginBuild.onLoad({ filter: /.*/, namespace: "quick-admission" }, () => ({ loader: "js", contents: `
          export function pauseRuntimeForSelection(runtime) { return runtime.pause(); }
          export async function prepareRuntimeRestore(runtime) { return runtime.prepare(); }
          export async function commitRuntimeRestore(transaction) { transaction.phase = "committed"; }
          export async function abortRuntimeRestore(transaction) { transaction.phase = "aborted"; }
          export async function finalizeRuntimeRestore(transaction, beforePublish) {
            transaction.checkBeforePublication();
            if (transaction.fail) throw Error("finalize rejected");
            transaction.phase = "finalized";
            beforePublish(null);
          }
        ` }));
      },
    }],
  });
  const { createQuickUi, encodeQuickContinuation, ConsoleModel } = await import(pathToFileURL(output));
  const scope = "a".repeat(64);
  const savedModel = new ConsoleModel();
  savedModel.systemLine("saved");
  const save = await encodeQuickContinuation(Uint8Array.of(1), savedModel.snapshot(), scope, "fingerprint", {
    files: [{ key: "saved.txt", path: "saved.txt", data: Uint8Array.of(9) }], deleted: [],
  });
  for (const mode of ["host", "reject", "stale", "rollback", "success", "rolling"]) {
    let model = new ConsoleModel();
    model.systemLine("old");
    const payload = new Uint8Array(1024 * 1024).fill(7);
    const overlay = { files: new Map([["old.txt", { path: "old.txt", data: payload }]]), deleted: new Set() };
    let current = true;
    let paused = false;
    let resumed = false;
    let status = "";
    let notice = "";
    let releaseRolling;
    let rollingStarted = false;
    const transaction = {
      phase: "prepared", fail: mode === "rollback",
      checkBeforePublication() {
        assert.equal(model.snapshot().history[0].text, "old");
        assert.equal(overlay.files.get("old.txt").data, payload);
        assert.equal(overlay.files.has("saved.txt"), false);
      },
    };
    const runtime = {
      pause() { paused = true; return { ready: Promise.resolve(), readyOrHost: Promise.resolve(mode === "host" ? "waitingHost" : "ready"), async resume() { paused = false; resumed = true; } }; },
      async prepare() {
        assert.equal(paused, true);
        if (mode === "reject") throw Error("snapshot rejected");
        if (mode === "stale") current = false;
        return transaction;
      },
    };
    const session = { runtime, memoryOverlay: overlay, quickScope: scope, runtimeEpoch: 1, replayFingerprint: "fingerprint", store: {
      async read() { assert.equal(paused, true); return save; },
    } };
    const ui = createQuickUi({
      elements: { input: null, quickSave: null, quickLoad: null, quickMode: null, memoryOnly: null },
      getSession: () => session, isCurrentSession: () => current, isRuntimeOwner: () => true,
      isSelectionBlocked: () => false, isLoading: () => false, coordinateSourceOperation: (_runtime, operation) => operation(),
      snapshotRuntimeForQuickSave: async () => Uint8Array.of(1), runtimeState: () => "waitingInput",
      getConsoleSnapshot: () => model.snapshot(),
      getPrompt: () => ({ value: "", position: null }),
      prepareConsoleRestore(snapshot) {
        const next = new ConsoleModel();
        next.restore(snapshot);
        return () => { model = next; };
      },
      rebindConsoleChoices: () => {}, renderConsole: () => {},
      setStatus: value => { status = value; }, setNotice: value => { notice = value; }, clearInputPresentation: () => {}, updateInputAvailability: () => {},
      canFocusInput: () => false, invalidateReplay: () => {}, invalidateImages: () => {}, ensureRollingReplay: async () => {
        rollingStarted = true;
        if (mode === "rolling") await new Promise(resolve => { releaseRolling = resolve; });
      },
    });
    const originalSlice = Uint8Array.prototype.slice;
    let oldCopies = 0;
    Uint8Array.prototype.slice = function (...args) { if (this === payload) oldCopies += 1; return originalSlice.apply(this, args); };
    try {
      await Promise.race([
        ui.load(),
        new Promise((_resolve, reject) => setTimeout(() => reject(new Error("quick load waited for optional replay")), 1000)),
      ]);
    } finally {
      Uint8Array.prototype.slice = originalSlice;
      releaseRolling?.();
    }
    assert.equal(resumed, true);
    assert.equal(paused, false);
    if (mode === "host") assert.match(status, /host request is pending/);
    if (mode === "reject" || mode === "stale") assert.equal(oldCopies, 0);
    if (mode === "rollback") {
      assert.match(status, /finalize rejected/);
      assert.equal(model.snapshot().history[0].text, "old");
      assert.equal(overlay.files.get("old.txt").data[0], 7);
      assert.equal(overlay.files.has("saved.txt"), false);
    }
    if (mode === "success" || mode === "rolling") {
      assert.equal(overlay.files.get("saved.txt").data[0], 9);
      assert.equal(model.snapshot().history[0].text, "saved");
      assert.equal(ui.busy(), false);
      assert.equal(notice, "Quick loaded");
      assert.equal(rollingStarted, true);
    }
  }
  console.log("quick load admission ok");
} finally {
  await rm(directory, { recursive: true, force: true });
}
