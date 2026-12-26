import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/launch-session-test.mjs";
const mocks = {
  "controller.js": `
    export class RuntimeSession {
      constructor(options, hooks) {
        if (globalThis.__launchMockThrow) throw new Error("runtime constructor failed");
        globalThis.__launchMockRuntime = this;
        this.options = options;
        this.hooks = hooks;
        this.disposeCalls = 0;
      }
      async dispose() {
        this.disposeCalls += 1;
        if (globalThis.__launchMockDisposeFailures > 0) {
          globalThis.__launchMockDisposeFailures -= 1;
          throw new Error("runtime dispose failed");
        }
      }
      async load() {
        this.options.onCompileProgress?.({ phase: "parse", completed: 1, total: 1, retainedSourceBytes: 0, instructionCount: 0 });
        this.options.onDiagnostic?.({ code: "WTEST", message: "test diagnostic", span: { source: 0, line: 1, column: 1, length: 1 } });
        this.options.onLoadReport?.({ stats: {}, elapsedMs: 10, cacheHit: false });
      }
    }
  `,
  "project.js": `
    export class ProjectHost {
      constructor() { this.disposed = 0; }
      loadFonts() { return Promise.resolve(0); }
      setImageInvalidator(value) { this.imageInvalidator = value; }
      dispose() { this.disposed += 1; }
      fontAvailable() { return true; }
      spriteCreated() { return Promise.resolve(true); }
      spriteState() { return Promise.resolve(0); }
      audio() { return Promise.resolve(0); }
      graphics() { return Promise.resolve(0); }
      readFile() { return Promise.resolve(null); }
      listFiles() { return Promise.resolve({ paths: [], found: false }); }
      writeFile() { return Promise.resolve(); }
      deleteFile() { return Promise.resolve(); }
    }
  `,
  "background.js": `
    export class BackgroundRenderer {
      constructor() { if (globalThis.__launchMockBackgroundThrow) throw new Error("background setup failed"); }
      dispose() {}
      set() { return Promise.resolve(); }
      remove() {}
      clear() {}
    }
  `,
  "client-background.js": `
    export class ClientBackgroundRenderer { dispose() {} }
  `,
  "html-layout.js": `
    export class HtmlLayoutService { dispose() {} layout() { return Promise.resolve({ integer: 0, strings: [] }); } }
  `,
  "input-state.js": `export class InputState { setClientBackground(value) { this.clientBackground = value; } keyState() { return 0; } mousePosition() { return 0; } hoveredButton() { return ""; } }`,
  "console-model.js": `
    export class ConsoleRenderer {
      setImageResolver(value) { this.imageResolver = value; }
      setTooltipImageResolver(value) { this.tooltipResolver = value; }
      invalidateImages() {}
    }
  `,
};

await build({
  stdin: {
    contents: [
      'export { createLaunchSession, createPreparedLaunchRuntime } from "./web/runtime/launch-session.ts";',
      'export { createRuntimeHostAdapter } from "./web/runtime/runtime-host-adapter.ts";',
      'export { createActiveGame } from "./web/runtime/active-game.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "launch-session-test-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node20",
  outfile: bundle,
  plugins: [{
    name: "launch-session-mocks",
    setup(pluginBuild) {
      pluginBuild.onResolve({ filter: /\.js$/ }, (args) => {
        const name = args.path.split("/").pop();
        return name && mocks[name] ? { path: name, namespace: "launch-mock" } : undefined;
      });
      pluginBuild.onLoad({ filter: /.*/, namespace: "launch-mock" }, (args) => ({
        contents: mocks[args.path],
        loader: "js",
      }));
    },
  }],
});

const api = await import(`${pathToFileURL(bundle).href}?test=${Date.now()}`);

function adapter() {
  let disposeCalls = 0;
  return {
    capabilities: {},
    fontsReady: Promise.resolve(0),
    setOwner() {},
    dispose() { disposeCalls += 1; },
    get disposeCalls() { return disposeCalls; },
  };
}

function launchOptions(adapterValue, state = { current: true }) {
  return {
    epoch: 1,
    isLaunchCurrent: () => state.current,
    isRuntimeCurrent: () => state.current,
    adapter: adapterValue,
    onEvent() {},
    onDiagnostic() {},
    onCompileProgress() {},
  };
}

globalThis.__launchMockThrow = true;
const constructorAdapter = adapter();
assert.throws(
  () => api.createLaunchSession(launchOptions(constructorAdapter)),
  /runtime constructor failed/,
);
assert.equal(constructorAdapter.disposeCalls, 1);
globalThis.__launchMockThrow = false;

const disposeAdapter = adapter();
globalThis.__launchMockDisposeFailures = 1;
const disposable = api.createLaunchSession(launchOptions(disposeAdapter));
const firstDispose = disposable.dispose();
const secondDispose = disposable.dispose();
assert.strictEqual(firstDispose, secondDispose);
await assert.rejects(firstDispose, /runtime dispose failed/);
assert.equal(disposeAdapter.disposeCalls, 0);
await disposable.dispose();
assert.equal(disposeAdapter.disposeCalls, 1);
assert.equal(disposable.current(), false);

const staleState = { current: true };
const staleAdapter = adapter();
const staleOutput = [];
const stale = api.createLaunchSession({ ...launchOptions(staleAdapter, staleState), beforeOutput: event => { staleOutput.push(event); } });
const staleEvent = { type: "outputBatch", ops: [] };
stale.runtime.hooks.beforeOutput(staleEvent);
staleState.current = false;
stale.runtime.hooks.beforeOutput(staleEvent);
assert.equal(staleOutput.length, 1);
assert.equal(stale.current(), false);
await stale.dispose();
assert.equal(staleAdapter.disposeCalls, 1);

const preparedDiagnostics = [];
const preparedProgress = [];
const prepared = api.createPreparedLaunchRuntime({
  onDiagnostic: (diagnostic) => preparedDiagnostics.push(diagnostic),
  onCompileProgress: (progress) => preparedProgress.push(progress),
});
const preparedHost = prepared.runtime.options.host;
await prepared.runtime.load({});
assert.equal(preparedDiagnostics.length, 1);
assert.equal(preparedProgress.length, 1);
assert.equal(prepared.pendingDiagnostics.length, 1);
assert.equal(prepared.pendingLoadReport.elapsedMs, 10);
const adoptedAdapter = adapter();
adoptedAdapter.capabilities.lineString = () => "-";
const adoptedDiagnostics = [];
const adoptedReports = [];
const preparedOutput = [];
const adopted = api.createLaunchSession({
  ...launchOptions(adoptedAdapter),
  onDiagnostic: (diagnostic) => adoptedDiagnostics.push(diagnostic),
  onLoadReport: (report) => adoptedReports.push(report),
  beforeOutput: async (event) => { preparedOutput.push(event); },
}, prepared);
const outputEvent = { type: "outputBatch", ops: [{ op: "text", text: "before" }] };
await adopted.runtime.hooks.beforeOutput(outputEvent);
assert.deepEqual(preparedOutput, [outputEvent]);
assert.strictEqual(adopted.runtime.options.host, preparedHost);
assert.equal(preparedHost.lineString(), "-");
assert.equal(adoptedDiagnostics.length, 0);
assert.equal(adoptedReports.length, 0);
assert.equal(prepared.publishMetadata(), true);
assert.equal(adoptedDiagnostics.length, 1);
assert.equal(adoptedReports.length, 1);
assert.equal(prepared.publishMetadata(), false);
const laterDiagnostic = { code: "E_RELOAD" };
adopted.runtime.options.onDiagnostic(laterDiagnostic);
assert.deepEqual(adoptedDiagnostics, [...preparedDiagnostics, laterDiagnostic]);
assert.equal(prepared.pendingDiagnostics.length, 0);
assert.equal(prepared.pendingLoadReport, null);
await adopted.dispose();
assert.throws(
  () => api.createLaunchSession(launchOptions(adapter()), prepared),
  /prepared runtime is no longer available/,
);

const metadataState = { current: true };
const metadataPrepared = api.createPreparedLaunchRuntime();
await metadataPrepared.runtime.load({});
const metadataDiagnostics = [];
const metadataReports = [];
const metadataAdapter = adapter();
const metadataSession = api.createLaunchSession({
  ...launchOptions(metadataAdapter, metadataState),
  onDiagnostic: (diagnostic) => {
    metadataDiagnostics.push(diagnostic);
    metadataState.current = false;
  },
  onLoadReport: (report) => metadataReports.push(report),
}, metadataPrepared);
assert.equal(metadataPrepared.publishMetadata(), false);
assert.equal(metadataDiagnostics.length, 1);
assert.equal(metadataReports.length, 0);
metadataState.current = true;
assert.equal(metadataPrepared.publishMetadata(), true);
assert.equal(metadataReports.length, 1);
await metadataSession.dispose();

const pickerState = { current: true, launchEpoch: 1 };
const pickerAdapter = adapter();
const reports = [];
const pickerSession = api.createLaunchSession({
  ...launchOptions(pickerAdapter, pickerState),
  isLaunchCurrent: (epoch) => epoch === pickerState.launchEpoch,
  isRuntimeCurrent: () => pickerState.current,
  onLoadReport: (report) => reports.push(report),
});
const report = { stats: {}, elapsedMs: 10, cacheHit: false };
const publishReport = globalThis.__launchMockRuntime.options.onLoadReport;
publishReport(report);
pickerState.launchEpoch = 2;
assert.equal(pickerSession.current(), true);
assert.equal(pickerSession.launchCurrent(), false);
publishReport(report);
assert.equal(reports.length, 2, "active runtime must still publish after a cancelled selection");
pickerState.current = false;
publishReport(report);
assert.equal(reports.length, 2, "stale runtime must not replace the active report");
await pickerSession.dispose();
publishReport(report);
assert.equal(reports.length, 2, "disposed runtime must not publish reports");

const renderer = new (class {
  setImageResolver(value) { this.imageResolver = value; }
  setTooltipImageResolver(value) { this.tooltipResolver = value; }
  invalidateImages() {}
})();
const inputState = { setClientBackground(value) { this.clientBackground = value; } };
let activeOwner = "old";
const hostOptions = (owner) => ({
  provider: {},
  memoryOnly: () => false,
  overlay: { files: new Map(), deleted: new Set() },
  consoleElement: null,
  playfield: null,
  backgroundCanvas: null,
  clientBackgroundBack: null,
  clientBackgroundFront: null,
  renderer,
  islandRenderer: null,
  inputState,
  model: {
    lines: [],
    htmlLine() { return ""; },
    popPrintingHtml() { return ""; },
    expandRule(value) { return value; },
  },
  current: () => activeOwner === owner,
  callbacks: {
    outputLog: async () => {},
    textBox: () => 1,
    textBoxPosition: () => 1,
  },
});
const oldAdapter = api.createRuntimeHostAdapter(hostOptions("old"));
oldAdapter.setOwner({});
activeOwner = "new";
const newAdapter = api.createRuntimeHostAdapter(hostOptions("new"));
newAdapter.setOwner({});
const currentImageResolver = renderer.imageResolver;
oldAdapter.dispose();
assert.strictEqual(renderer.imageResolver, currentImageResolver);
assert.equal(typeof renderer.imageResolver, "function");
newAdapter.dispose();

const orphanRenderer = new (class {
  setImageResolver(value) { this.imageResolver = value; }
  setTooltipImageResolver(value) { this.tooltipResolver = value; }
  invalidateImages() {}
})();
const orphanAdapter = api.createRuntimeHostAdapter({
  ...hostOptions("orphan"),
  renderer: orphanRenderer,
  current: () => false,
});
orphanAdapter.dispose();
assert.equal(orphanRenderer.imageResolver, undefined);
assert.equal(orphanRenderer.tooltipResolver, undefined);

globalThis.__launchMockBackgroundThrow = true;
assert.throws(
  () => api.createRuntimeHostAdapter({
    ...hostOptions("failed"),
    consoleElement: {},
    playfield: {},
    backgroundCanvas: {},
  }),
  /background setup failed/,
);
globalThis.__launchMockBackgroundThrow = false;

function activeGameFixture(dispose) {
  const events = [];
  const state = { active: null };
  const runtime = {};
  const game = api.createActiveGame({
    runtime,
    runtimeEpoch: 1,
    provider: {},
    adapter: {},
    session: { dispose: () => { events.push("dispose"); return dispose(); } },
    memoryOverlay: {},
    projectName: "test",
    project: {},
    isRuntimeCurrent: (owner, epoch) => state.active === game && owner === runtime && epoch === 1,
    isSelectionBlocked: () => false,
    publish: (owner) => { state.active = owner; },
    unpublish: (owner) => {
      if (state.active !== owner) return;
      events.push("unpublish");
      state.active = null;
    },
  });
  game.publish();
  return { game, state, events };
}

let finishClose;
const normalClose = activeGameFixture(() => new Promise((resolve) => { finishClose = resolve; }));
const closing = normalClose.game.close();
assert.deepEqual(normalClose.events, ["dispose"]);
assert.equal(normalClose.state.active, normalClose.game);
finishClose();
assert.equal(await closing, true);
assert.deepEqual(normalClose.events, ["dispose", "unpublish"]);
assert.equal(normalClose.state.active, null);

let finishStaleClose;
const staleClose = activeGameFixture(() => new Promise((resolve) => { finishStaleClose = resolve; }));
const staleClosing = staleClose.game.close();
const replacement = {};
staleClose.state.active = replacement;
finishStaleClose();
assert.equal(await staleClosing, false);
assert.strictEqual(staleClose.state.active, replacement);
assert.deepEqual(staleClose.events, ["dispose"]);

let failures = 1;
const retryAbort = activeGameFixture(async () => {
  if (failures-- > 0) throw new Error("cleanup failed");
});
await assert.rejects(retryAbort.game.abort(), /cleanup failed/);
assert.deepEqual(retryAbort.events, ["dispose"]);
await retryAbort.game.abort();
assert.deepEqual(retryAbort.events, ["dispose", "dispose", "unpublish"]);
assert.equal(retryAbort.game.current(), false);

console.log("launch session ok");
