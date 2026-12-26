import assert from "node:assert/strict";
import { createServer } from "node:http";
import { resolve } from "node:path";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const scope = "a".repeat(64);
const otherScope = "b".repeat(64);
const entry = await build({
  stdin: {
    contents: [
      'export { createQuickUi } from "./web/runtime/quick-ui.ts";',
      'export { ConsoleModel } from "./web/runtime/console-model.ts";',
      'export { ConsoleRenderer } from "./web/runtime/console-renderer.ts";',
      'export { ProjectHost } from "./web/runtime/project.ts";',
      'export { createMemoryWriteOverlay, writeMemoryOverlay } from "./web/runtime/project-memory-overlay.ts";',
      'export { decodeQuickContinuation, encodeQuickContinuation } from "./web/runtime/continuation.ts";',
      'export { decodePacket, encodePacket } from "./web/runtime/protocol.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "quick-compatibility-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraQuickCompatibilityTest",
  platform: "browser",
  write: false,
  plugins: [{
    name: "quick-compatibility-controller-mock",
    setup(pluginBuild) {
      pluginBuild.onResolve({ filter: /(?:^|\/)controller\.js$/ }, () => ({
        path: "controller.js",
        namespace: "quick-compatibility-mock",
      }));
      pluginBuild.onLoad({ filter: /^controller\.js$/, namespace: "quick-compatibility-mock" }, () => ({
        loader: "js",
        contents: `
          export function pauseRuntimeForSelection() { return { ready: Promise.resolve(), readyOrHost: Promise.resolve("ready"), async resume() {} }; }
          export async function prepareRuntimeRestore(runtime, bytes) {
            runtime.prepareStarted?.();
            if (runtime.prepareGate) await runtime.prepareGate;
            return { runtime, bytes: bytes.slice(), previousBytes: runtime.bytes.slice(), phase: "prepared" };
          }
          export async function commitRuntimeRestore(transaction) {
            transaction.runtime.bytes = transaction.bytes.slice();
            transaction.phase = "committed";
            transaction.runtime.committed?.();
          }
          export async function abortRuntimeRestore(transaction) {
            transaction.runtime.abortStarted?.();
            if (transaction.runtime.abortGate) await transaction.runtime.abortGate;
            transaction.runtime.bytes = transaction.previousBytes.slice();
            transaction.phase = "aborted";
          }
          export async function finalizeRuntimeRestore(transaction, beforePublish) {
            transaction.runtime.finalizeStarted?.();
            if (transaction.runtime.finalizeGate) await transaction.runtime.finalizeGate;
            transaction.phase = "finalized";
            beforePublish?.(transaction.runtime.finalizeEvent ?? null);
            if (transaction.runtime.failPublication) throw new Error("forced publication failure");
          }
        `,
      }));
    },
  }],
});

const browser = await launchChromium({
  executablePath: process.env.BRERA_CHROMIUM_EXECUTABLE ??
    resolve("build/browsers/chromium-1228/chrome-linux64/chrome"),
});
const server = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  response.end("<!doctype html><meta charset='utf-8'><div id='console'></div>");
});

await new Promise((resolveServer) => server.listen(0, "127.0.0.1", resolveServer));
const address = server.address();
assert.ok(address && typeof address === "object");
const page = await browser.newPage();

try {
  await page.goto(`http://127.0.0.1:${address.port}/`);
  await page.addScriptTag({ content: entry.outputFiles[0].text });
  const result = await page.evaluate(async ({ scope: currentScope, otherScope: mismatchedScope }) => {
    const makePng = async (color) => {
      const canvas = new OffscreenCanvas(1, 1);
      const context = canvas.getContext("2d");
      context.fillStyle = color;
      context.fillRect(0, 0, 1, 1);
      return new Uint8Array(
        await (await canvas.convertToBlob({ type: "image/png" })).arrayBuffer(),
      );
    };
    const readPixel = async (image) => {
      const response = await fetch(image.url);
      const bitmap = await createImageBitmap(await response.blob());
      try {
        const canvas = new OffscreenCanvas(bitmap.width, bitmap.height);
        const context = canvas.getContext("2d", { willReadFrequently: true });
        context.drawImage(bitmap, 0, 0);
        return [...context.getImageData(0, 0, 1, 1).data];
      } finally {
        bitmap.close();
      }
    };
    const waitFor = async (condition, message) => {
      const deadline = performance.now() + 10_000;
      while (!await condition()) {
        if (performance.now() >= deadline) throw new Error(message);
        await new Promise(resolve => setTimeout(resolve, 10));
      }
    };
    const red = await makePng("#ff0000");
    const blue = await makePng("#0000ff");
    const files = new Map([
      ["resources/sprites.csv", new TextEncoder().encode("PIC,pic.png\n")],
      ["resources/pic.png", red],
    ]);
    const provider = {
      kind: "memory",
      capabilities: { list: true, read: true, write: false, delete: false },
      identity: "quick-compatibility",
      writable: false,
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [...files.keys()].map((value) => ({ path: value, directory: false }));
        }
        return [];
      },
      async readFile(path) {
        return files.get(path)?.slice() ?? null;
      },
      async writeFile() {},
      async deleteFile() {},
    };
    const overlay = {
      files: new Map([["save.dat", { path: "SAVE.DAT", data: Uint8Array.of(1) }]]),
      deleted: new Set(["gone.dat"]),
    };
    const host = new BreraQuickCompatibilityTest.ProjectHost(provider, () => true, overlay);
    const model = new BreraQuickCompatibilityTest.ConsoleModel();
    const imageOp = {
      op: "image",
      source: "PIC",
      buttonSource: null,
      mappingSource: null,
      height: 1,
      heightPx: false,
      width: 1,
      widthPx: false,
      y: 0,
      yPx: false,
      alt: "",
      value: null,
    };
    const consoleSnapshot = (label) => {
      const snapshotModel = new BreraQuickCompatibilityTest.ConsoleModel();
      snapshotModel.apply([{ op: "text", text: label }, { op: "newline" }, imageOp, { op: "newline" }]);
      return snapshotModel.snapshot();
    };
    model.apply([{ op: "text", text: "live" }, { op: "newline" }, imageOp, { op: "newline" }]);
    const state = {
      statuses: [],
      notices: [],
      imageCalls: [],
      imageInvalidations: 0,
      replayInvalidations: 0,
      replaySeedBusy: [],
    };
    const renderer = new BreraQuickCompatibilityTest.ConsoleRenderer(document.querySelector("#console"));
    renderer.setImageResolver(async (name) => {
      const image = await host.spriteImage(name);
      state.imageCalls.push({ name, pixel: image ? await readPixel(image) : null });
      return image;
    });
    const renderConsole = () => renderer.render(model.lines);
    renderConsole();
    await waitFor(() => state.imageCalls.some(({ pixel }) => pixel?.[0] === 255),
      "initial image did not resolve");

    const runtime = { bytes: Uint8Array.of(1), state: "waitingInput" };
    const store = {
      value: null,
      async write(value) {
        this.value = value.slice();
        return "browser";
      },
      async read() {
        return this.value?.slice() ?? null;
      },
    };
    const session = {
      runtime,
      store,
      memoryOverlay: overlay,
      extensionScoped: true,
      quickScope: currentScope,
      launchEpoch: 1,
      runtimeEpoch: 1,
      replayFingerprint: "current-fingerprint",
    };
    let saveSnapshotOverride = null;
    const ui = BreraQuickCompatibilityTest.createQuickUi({
      elements: { input: null, quickSave: null, quickLoad: null, quickMode: null, memoryOnly: null },
      getSession: () => session,
      isCurrentSession: (candidate) => candidate === session,
      isRuntimeOwner: () => true,
      isSelectionBlocked: () => false,
      isLoading: () => false,
      coordinateSourceOperation: (_runtime, operation) => operation(),
      snapshotRuntimeForQuickSave: async (candidate) => candidate.bytes.slice(),
      runtimeState: (candidate) => candidate.state,
      getConsoleSnapshot: () => saveSnapshotOverride ?? model.snapshot(),
      getPrompt: () => ({ value: "", position: null }),
      prepareConsoleRestore: (value) => () => model.restore(value),
      rebindConsoleChoices: () => {},
      renderConsole,
      setStatus: (value) => state.statuses.push(value),
      setNotice: (value) => state.notices.push(value),
      clearInputPresentation: () => {},
      updateInputAvailability: () => {},
      canFocusInput: () => false,
      invalidateReplay: () => {
        state.replayInvalidations += 1;
      },
      invalidateImages: () => {
        state.imageInvalidations += 1;
        renderer.invalidateImages();
      },
      ensureRollingReplay: async () => {
        state.replaySeedBusy.push(ui.busy());
      },
    });

    await ui.save();
    const saved = BreraQuickCompatibilityTest.decodeQuickContinuation(store.value);
    if (saved.version !== 1 || saved.scope !== currentScope) throw new Error("scope was not saved");
    const previousSave = store.value;
    saveSnapshotOverride = model.snapshot();
    saveSnapshotOverride.style = null;
    await ui.save();
    const invalidSaveStatus = state.statuses.at(-1);
    const invalidSavePreserved = store.value === previousSave;
    saveSnapshotOverride = null;

    model.restore(consoleSnapshot("before-scope-reject"));
    runtime.bytes = Uint8Array.of(9);
    overlay.files.clear();
    overlay.files.set("live.dat", { path: "LIVE.DAT", data: Uint8Array.of(9) });
    overlay.deleted.clear();
    const beforeScopeReject = {
      bytes: [...runtime.bytes],
      console: model.snapshot().history[0].text,
      files: [...overlay.files.keys()],
    };
    store.value = await BreraQuickCompatibilityTest.encodeQuickContinuation(
      Uint8Array.of(4),
      consoleSnapshot("wrong-scope"),
      mismatchedScope,
      "old-fingerprint",
      { files: [], deleted: [] },
    );
    const mismatchedStoredBytes = [...store.value];
    await ui.load();
    const afterScopeReject = {
      bytes: [...runtime.bytes],
      console: model.snapshot().history[0].text,
      files: [...overlay.files.keys()],
    };
    if (JSON.stringify(afterScopeReject) !== JSON.stringify(beforeScopeReject) ||
      JSON.stringify([...store.value]) !== JSON.stringify(mismatchedStoredBytes)) {
      throw new Error("scope mismatch changed active state or storage");
    }

    store.value = BreraQuickCompatibilityTest.encodePacket({
      kind: "brera-quick-continuation",
      version: 2,
      runtime: Uint8Array.of(5),
      console: consoleSnapshot("wrong-fingerprint"),
      fingerprint: "different-fingerprint",
      memoryOverlay: { files: [], deleted: [] },
    });
    await ui.load();
    const afterUnsupportedReject = {
      bytes: [...runtime.bytes],
      console: model.snapshot().history[0].text,
      files: [...overlay.files.keys()],
    };
    if (JSON.stringify(afterUnsupportedReject) !== JSON.stringify(afterScopeReject)) {
      throw new Error("unsupported quick save changed active state");
    }

    files.set("resources/pic.png", blue);
    if (!await host.reloadResources()) throw new Error("resource reload was not committed");
    state.imageCalls.length = 0;
    store.value = await BreraQuickCompatibilityTest.encodeQuickContinuation(
      Uint8Array.of(6),
      consoleSnapshot("restored"),
      currentScope,
      "old-fingerprint",
      { files: [{ key: "save.dat", path: "SAVE.DAT", data: Uint8Array.of(7) }], deleted: [] },
    );
    await ui.load();
    await waitFor(async () => {
      const image = document.querySelector(".console-image img");
      if (!image?.complete || image.naturalWidth !== 1) return false;
      const pixel = await readPixel({ url: image.src });
      return pixel[0] === 0 && pixel[1] === 0 && pixel[2] === 255;
    }, "restored console did not render the current PNG");
    const usedCurrentResource = state.imageCalls.some(({ pixel }) =>
      pixel?.[0] === 0 && pixel?.[1] === 0 && pixel?.[2] === 255,
    );

    files.delete("resources/pic.png");
    if (!await host.reloadResources()) throw new Error("missing-resource reload was not committed");
    renderer.invalidateImages();
    await waitFor(() => document.querySelector(".console-image-fallback") !== null,
      "removed image did not use console fallback");
    const fallback = document.querySelector(".console-image-fallback")?.textContent ?? null;
    const failureRuntime = {
      bytes: Uint8Array.of(8),
      state: "ready",
      failPublication: false,
      async start() {
        throw new Error("forced start failure");
      },
    };
    const failureSession = {
      runtime: failureRuntime,
      store: {
        async read() {
          return BreraQuickCompatibilityTest.encodeQuickContinuation(
            Uint8Array.of(9),
            model.snapshot(),
            currentScope,
            "current-fingerprint",
            { files: [], deleted: [] },
          );
        },
      },
      memoryOverlay: null,
      extensionScoped: false,
      quickScope: currentScope,
      launchEpoch: 1,
      runtimeEpoch: 1,
      replayFingerprint: "current-fingerprint",
    };
    let failureStatus = "";
    let failureNotice = "";
    let failureReplayInvalidations = 0;
    const failureUi = BreraQuickCompatibilityTest.createQuickUi({
      elements: { input: null, quickSave: null, quickLoad: null, quickMode: null, memoryOnly: null },
      getSession: () => failureSession,
      isCurrentSession: (candidate) => candidate === failureSession,
      isRuntimeOwner: () => true,
      isSelectionBlocked: () => false,
      isLoading: () => false,
      coordinateSourceOperation: (_runtime, operation) => operation(),
      snapshotRuntimeForQuickSave: async () => Uint8Array.of(1),
      runtimeState: (candidate) => candidate.state,
      getConsoleSnapshot: () => model.snapshot(),
      getPrompt: () => ({ value: "", position: null }),
      prepareConsoleRestore: (snapshot) => () => model.restore(snapshot),
      rebindConsoleChoices: () => {},
      renderConsole: () => {},
      setStatus: (value) => { failureStatus = value; },
      setNotice: (value) => { failureNotice = value; },
      clearInputPresentation: () => {},
      updateInputAvailability: () => {},
      canFocusInput: () => false,
      invalidateReplay: () => { failureReplayInvalidations += 1; },
      invalidateImages: () => {},
      ensureRollingReplay: async () => {},
    });
    await failureUi.load();
    const startFailure = {
      bytes: [...failureRuntime.bytes],
      replayInvalidations: failureReplayInvalidations,
      status: failureStatus,
      notice: failureNotice,
      state: failureRuntime.state,
    };
    failureRuntime.failPublication = true;
    failureStatus = "";
    failureNotice = "";
    failureReplayInvalidations = 0;
    await failureUi.load();
    const result = {
      restoredBytes: [...runtime.bytes],
      restoredConsole: model.snapshot().history[0].text,
      restoredFile: [...overlay.files.get("save.dat").data],
      imageInvalidations: state.imageInvalidations,
      replayInvalidations: state.replayInvalidations,
      replaySeedBusy: state.replaySeedBusy,
      usedCurrentResource,
      fallback,
      invalidSaveStatus,
      invalidSavePreserved,
      statuses: state.statuses,
      startFailure,
      publicationFailure: {
        bytes: [...failureRuntime.bytes],
        replayInvalidations: failureReplayInvalidations,
        status: failureStatus,
        notice: failureNotice,
        state: failureRuntime.state,
      },
    };
    host.dispose();
    return result;
  }, { scope, otherScope });

  assert.deepEqual(result.restoredBytes, [6]);
  assert.equal(result.restoredConsole, "restored");
  assert.deepEqual(result.restoredFile, [7]);
  assert.ok(result.imageInvalidations >= 1, "successful quick load did not invalidate image caches");
  assert.equal(result.replayInvalidations, 1, "successful quick load did not reset replay state");
  assert.ok(result.replaySeedBusy.length > 0 && result.replaySeedBusy.every((busy) => !busy),
    "quick load kept input busy during optional rolling replay setup");
  assert.equal(result.usedCurrentResource, true, "restored console did not use current ProjectHost PNG");
  assert.equal(result.fallback, "", "removed image did not use console fallback");
  assert.equal(result.invalidSavePreserved, true, "an invalid encoded console must not replace the previous save");
  assert.match(result.invalidSaveStatus, /^Quick save failed: invalid console snapshot/);
  assert.ok(result.statuses.some((value) => value.includes("different project or extension")));
  assert.deepEqual(result.startFailure, {
    bytes: [9],
    replayInvalidations: 1,
    status: "Quick load failed: forced start failure",
    notice: "",
    state: "ready",
  });
  assert.deepEqual(result.publicationFailure, {
    bytes: [9],
    replayInvalidations: 1,
    status: "Quick load failed: forced publication failure",
    notice: "",
    state: "ready",
  });

  const overlaySave = await page.evaluate(async () => {
    const api = BreraQuickCompatibilityTest;
    const large = new Uint8Array(65 * 1024 * 1024);
    const overlay = { files: new Map([["large.dat", { path: "large.dat", data: large }]]), deleted: new Set() };
    const model = new api.ConsoleModel();
    let onSnapshot;
    let stored = Uint8Array.of(42);
    let wrote = false;
    let status = "";
    let copies = 0;
    let runtimeBytes = Uint8Array.of(1);
    const session = {
      runtime: {},
      store: { async write(data) { wrote = true; stored = data.slice(); return "browser"; } },
      memoryOverlay: overlay,
      extensionScoped: false,
      quickScope: "c".repeat(64),
      launchEpoch: 1,
      runtimeEpoch: 1,
      replayFingerprint: "fingerprint",
    };
    const ui = api.createQuickUi({
      elements: { input: null, quickSave: null, quickLoad: null, quickMode: null, memoryOnly: null },
      getSession: () => session,
      isCurrentSession: (value) => value === session,
      isRuntimeOwner: () => true,
      isSelectionBlocked: () => false,
      isLoading: () => false,
      coordinateSourceOperation: (_runtime, operation) => operation(),
      snapshotRuntimeForQuickSave: async () => runtimeBytes,
      runtimeState: () => "waitingInput",
      getConsoleSnapshot: () => model.snapshot(),
      getPrompt: () => {
        if (onSnapshot) queueMicrotask(onSnapshot);
        return { value: "", position: null };
      },
      setStatus: (value) => { status = value; },
      setNotice: () => {},
      updateInputAvailability: () => {},
      canFocusInput: () => false,
    });
    const slice = Uint8Array.prototype.slice;
    Uint8Array.prototype.slice = function (...args) {
      if (this === large) copies += 1;
      return slice.apply(this, args);
    };
    try {
      await ui.save();
    } finally {
      Uint8Array.prototype.slice = slice;
    }
    const rejected = { copies, status, wrote, stored: [...stored], busy: ui.busy() };
    const small = Uint8Array.of(4);
    overlay.files.clear();
    overlay.files.set("small.dat", { path: "small.dat", data: small });
    await ui.save();
    small[0] = 9;
    const saved = api.decodeQuickContinuation(stored);
    const owned = api.createMemoryWriteOverlay();
    session.memoryOverlay = owned;
    const replace = value => api.writeMemoryOverlay(owned.files, owned.deleted, "large.dat", "large.dat", new Uint8Array(2 * 1024 * 1024).fill(value));
    replace(4);
    onSnapshot = () => replace(8);
    await ui.save();
    const captured = api.decodeQuickContinuation(stored).memoryOverlay.files[0].data;
    onSnapshot = undefined;
    session.memoryOverlay = overlay;
    const file = new Uint8Array(32 * 1024 * 1024);
    runtimeBytes = new Uint8Array(33 * 1024 * 1024);
    overlay.files.clear();
    overlay.files.set("combined.dat", { path: "combined.dat", data: file });
    stored = Uint8Array.of(43);
    wrote = false;
    status = "";
    copies = 0;
    Uint8Array.prototype.slice = function (...args) {
      if (this === file || this === runtimeBytes) copies += 1;
      return slice.apply(this, args);
    };
    try {
      await ui.save();
    } finally {
      Uint8Array.prototype.slice = slice;
    }
    return {
      rejected,
      saved: [...saved.memoryOverlay.files[0].data],
      replaced: [captured[0], captured.at(-1), owned.files.get("large.dat").data[0]],
      combined: { copies, status, wrote, stored: [...stored], busy: ui.busy() },
    };
  });
  assert.deepEqual(overlaySave, {
    rejected: { copies: 0, status: "Quick save failed: quick save exceeds 64 MiB; memory-only files and runtime state share this limit", wrote: false, stored: [42], busy: false },
    saved: [4],
    replaced: [4, 4, 8],
    combined: { copies: 0, status: "Quick save failed: quick save exceeds 64 MiB; memory-only files and runtime state share this limit", wrote: false, stored: [43], busy: false },
  });

  const largeConsole = await page.evaluate(async () => {
    const api = BreraQuickCompatibilityTest;
    const model = new api.ConsoleModel();
    model.apply([
      { op: "plainText", text: "h".repeat(3 * 1024 * 1024) },
      { op: "newline" },
      { op: "button", label: "o".repeat(7 * 1024 * 1024), value: { type: "int", value: 1 } },
      { op: "htmlIsland", ops: [{ op: "plainText", text: "i".repeat(2 * 1024 * 1024) }, { op: "newline" }] },
    ]);
    const runtime = { bytes: Uint8Array.of(1), state: "waitingInput" };
    let stored = null;
    let status = "";
    let notice = "";
    const session = {
      runtime,
      store: {
        async write(data) { stored = data; return "browser"; },
        async read() { return stored; },
      },
      memoryOverlay: null,
      extensionScoped: false,
      quickScope: "c".repeat(64),
      launchEpoch: 1,
      runtimeEpoch: 1,
      replayFingerprint: "fingerprint",
    };
    const ui = api.createQuickUi({
      elements: { input: null, quickSave: null, quickLoad: null, quickMode: null, memoryOnly: null },
      getSession: () => session,
      isCurrentSession: (value) => value === session,
      isRuntimeOwner: () => true,
      isSelectionBlocked: () => false,
      isLoading: () => false,
      coordinateSourceOperation: (_runtime, operation) => operation(),
      snapshotRuntimeForQuickSave: async () => runtime.bytes,
      runtimeState: () => runtime.state,
      getConsoleSnapshot: () => model.snapshot(),
      getPrompt: () => ({ value: "", position: null }),
      prepareConsoleRestore: (snapshot) => () => model.restore(snapshot),
      rebindConsoleChoices: () => {},
      renderConsole: () => {},
      setStatus: (value) => { status = value; },
      setNotice: (value) => { notice = value; },
      clearInputPresentation: () => {},
      updateInputAvailability: () => {},
      canFocusInput: () => false,
      invalidateReplay: () => {},
      invalidateImages: () => {},
      ensureRollingReplay: async () => {},
    });
    await ui.save();
    const saved = notice;
    model.reset();
    await ui.load();
    const snapshot = model.snapshot();
    return {
      saved, notice, status,
      history: snapshot.history[0]?.text.length,
      open: snapshot.open[0]?.text.length,
      pending: snapshot.pendingChoices.length,
      island: snapshot.island?.history[0]?.text.length,
    };
  });
  assert.deepEqual(largeConsole, {
    saved: "Quick saved (browser)", notice: "Quick loaded", status: "",
    history: 3 * 1024 * 1024, open: 7 * 1024 * 1024, pending: 1, island: 2 * 1024 * 1024,
  });

  const epochRace = await page.evaluate(async () => {
    const api = BreraQuickCompatibilityTest;
    const scope = "c".repeat(64);
    const target = new api.ConsoleModel();
    target.apply([{ op: "text", text: "target" }, { op: "newline" }]);
    const continuation = await api.encodeQuickContinuation(
      Uint8Array.of(2), target.snapshot(), scope, "fingerprint", { files: [], deleted: [] },
    );
    const makeUi = ({ runtime, model }) => {
      let epoch = 1;
      const state = { replay: 0, images: 0, rolling: 0, rebind: 0 };
      const session = {
        runtime,
        store: { async read() { return continuation.slice(); } },
        memoryOverlay: null,
        extensionScoped: false,
        quickScope: scope,
        launchEpoch: 1,
        runtimeEpoch: 1,
        replayFingerprint: "fingerprint",
      };
      const ui = api.createQuickUi({
        elements: { input: null, quickSave: null, quickLoad: null, quickMode: null, memoryOnly: null },
        getSession: () => session,
        isCurrentSession: (candidate) => candidate === session && epoch === candidate.launchEpoch,
        isRuntimeOwner: () => true,
        isSelectionBlocked: () => false,
        isLoading: () => false,
        coordinateSourceOperation: (_runtime, operation) => operation(),
        snapshotRuntimeForQuickSave: async () => runtime.bytes.slice(),
        runtimeState: () => runtime.state,
        getConsoleSnapshot: () => model.snapshot(),
        getPrompt: () => ({ value: "", position: null }),
        prepareConsoleRestore: (snapshot) => () => model.restore(snapshot),
        rebindConsoleChoices: () => { state.rebind += 1; },
        renderConsole: () => {},
        setStatus: () => {},
        setNotice: () => {},
        clearInputPresentation: () => {},
        updateInputAvailability: () => {},
        canFocusInput: () => false,
        invalidateReplay: () => { state.replay += 1; },
        invalidateImages: () => { state.images += 1; },
        ensureRollingReplay: async () => { state.rolling += 1; },
      });
      return { state, ui, setEpoch: (value) => { epoch = value; } };
    };

    let releaseAbort;
    let abortStarted;
    const abortStartedPromise = new Promise((resolve) => { abortStarted = resolve; });
    const abortRuntime = { bytes: Uint8Array.of(1), state: "waitingInput" };
    abortRuntime.abortGate = new Promise((resolve) => { releaseAbort = resolve; });
    abortRuntime.abortStarted = () => abortStarted();
    const abortModel = new api.ConsoleModel();
    abortModel.apply([{ op: "text", text: "before" }, { op: "newline" }]);
    const abortUi = makeUi({
      runtime: abortRuntime,
      model: abortModel,
    });
    abortRuntime.committed = () => abortUi.setEpoch(2);
    const abortLoad = abortUi.ui.load();
    await abortStartedPromise;
    releaseAbort();
    await abortLoad;

    let releaseFinalize;
    let finalizeStarted;
    const finalizeStartedPromise = new Promise((resolve) => { finalizeStarted = resolve; });
    const finalizeRuntime = {
      bytes: Uint8Array.of(1),
      state: "ready",
      startCalls: 0,
      finalizeEvent: { type: "needInput" },
      async start() {
        this.startCalls += 1;
        this.state = "running";
      },
    };
    finalizeRuntime.finalizeGate = new Promise((resolve) => { releaseFinalize = resolve; });
    const finalizeModel = new api.ConsoleModel();
    finalizeModel.apply([{ op: "text", text: "before" }, { op: "newline" }]);
    const finalizeUi = makeUi({
      runtime: finalizeRuntime,
      model: finalizeModel,
    });
    finalizeRuntime.finalizeStarted = () => {
      finalizeStarted();
      finalizeUi.setEpoch(2);
    };
    const finalizeLoad = finalizeUi.ui.load();
    await finalizeStartedPromise;
    const whileFinalizing = finalizeModel.snapshot().history[0]?.text;
    releaseFinalize();
    await finalizeLoad;
    return {
      abort: {
        bytes: [...abortRuntime.bytes],
        console: abortModel.snapshot().history[0]?.text,
        replay: abortUi.state.replay,
      },
      finalize: {
        bytes: [...finalizeRuntime.bytes],
        console: finalizeModel.snapshot().history[0]?.text,
        whileFinalizing,
        replay: finalizeUi.state.replay,
        images: finalizeUi.state.images,
        rolling: finalizeUi.state.rolling,
        rebind: finalizeUi.state.rebind,
        startCalls: finalizeRuntime.startCalls,
        state: finalizeRuntime.state,
      },
    };
  });
  assert.deepEqual(epochRace, {
    abort: { bytes: [1], console: "before", replay: 0 },
    finalize: { bytes: [2], console: "target", whileFinalizing: "before", replay: 1, images: 1, rolling: 1, rebind: 1, startCalls: 1, state: "running" },
  });

  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const source = "@SYSTEM_TITLE\n#DIM COUNTER\nPRINTL initial\nINPUT\n$LOOP\nCOUNTER += 1\nPRINTFORML n={COUNTER}\nINPUT\nGOTO LOOP\n";
    const file = {
      kind: "file", name: "MAIN.ERB",
      async getFile() { return new File([source], this.name, { lastModified: 1 }); },
    };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "quick-replay-reset",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException("missing", "NotFoundError");
      },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    });
    const memory = document.querySelector("#setting-memory-only-writes");
    memory.checked = true;
    memory.dispatchEvent(new Event("change", { bubbles: true }));
    const rolling = document.querySelector("#setting-rolling-replay");
    rolling.checked = true;
    rolling.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await page.locator("#quick-save").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.startsWith("Quick saved"));
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await page.locator("#close-editor").click();
  await page.locator("#command-input").fill("1");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("n=1") &&
    document.querySelector("#status")?.dataset.inputKind === "integer");
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Quick loaded");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  assert.equal(await page.locator("#editor-replay-status").textContent(), "Replay recorder reset after quick load.");
  assert.equal(await page.locator("#editor-replay-record").isEnabled(), true);
  assert.equal(await page.locator("#editor-replay-export").isDisabled(), true);
  assert.equal(await page.locator("#editor-replay-recent").isEnabled(), true);
  assert.doesNotMatch(await page.locator("#console").textContent(), /n=1/);
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
} finally {
  await page.close();
  await browser.close();
  await new Promise((resolveServer) => server.close(resolveServer));
}

console.log("quick compatibility browser ok");
