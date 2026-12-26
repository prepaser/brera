import assert from "node:assert/strict";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

const directory = await mkdtemp(join(tmpdir(), "brera-recent-test-"));
const outfile = join(directory, "store.mjs");
const nativeOutfile = join(directory, "native.mjs");
let stored = null;
let readDelay = 0;
let writeDelay = 0;
let failWrites = false;
const writes = [];
await build({
  stdin: {
    contents: 'export * from "./web/runtime/recent-selection-store.ts"; export * from "./web/runtime/desktop-restart.ts";',
    resolveDir: process.cwd(),
    sourcefile: "recent-selection-store-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
  plugins: [{
    name: "settings-stub",
    setup(plugin) {
      plugin.onResolve({ filter: /^\.\/settings-store\.js$/ }, () => ({ path: "settings-stub", namespace: "settings" }));
      plugin.onLoad({ filter: /.*/, namespace: "settings" }, () => ({
        contents: `
          let settingsLock = Promise.resolve();
          export function withSettingsLock(_key, operation) {
            let release;
            const acquired = settingsLock;
            settingsLock = new Promise(resolve => { release = resolve; });
            return acquired.then(async () => {
              try { return await operation(); }
              finally { release(); }
            });
          }
          export async function readSettingsStrict() {
            await new Promise(resolve => setTimeout(resolve, globalThis.__recentReadDelay));
            if (globalThis.__recentReadFailure) throw new Error("forced settings read failure");
            return globalThis.__recentStored;
          }
          export function updateSettings(_key, updater) {
            return withSettingsLock(_key, async () => {
              const value = await readSettingsStrict();
              const next = await updater(value);
              await writeSettings(next);
              return next;
            });
          }
          export async function writeSettings(value) {
            await new Promise(resolve => setTimeout(resolve, globalThis.__recentWriteDelay));
            if (globalThis.__recentFailWrites) throw new Error("forced write failure");
            globalThis.__recentWrites.push(value);
            globalThis.__recentStored = value;
          }
        `,
        loader: "js",
      }));
    },
  }],
});
await build({
  stdin: {
    contents: `
      export { RecentSelectionHistory } from "./web/runtime/recent-selection-store.ts";
      export { flushSettingsWrites } from "./web/runtime/settings-store.ts";
    `,
    resolveDir: process.cwd(),
    sourcefile: "recent-selection-native-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile: nativeOutfile,
});
globalThis.__recentStored = stored;
globalThis.__recentWrites = writes;
globalThis.__recentFailWrites = failWrites;
globalThis.__recentReadDelay = readDelay;
globalThis.__recentWriteDelay = writeDelay;
globalThis.__recentReadFailure = false;
const { RecentSelectionHistory, normalizeSources, encodeRestartContext, decodeRestartContext } = await import(`${pathToFileURL(outfile).href}?${Date.now()}`);

const restartCollection = { kind: "url", name: "Extensions", url: "https://example.test/extensions/" };
assert.deepEqual(normalizeSources([{ ...restartCollection, packages: [] }]), [{ ...restartCollection, packages: [] }]);
assert.deepEqual(normalizeSources([{ ...restartCollection, packages: [{ path: "a", id: "a", name: "A", priority: -3 }] }]), [{ ...restartCollection, packages: [{ path: "a", id: "a", name: "A", priority: -3 }] }]);

const restartPackages = Array.from({ length: 50 }, (_, index) => ({ path: `package${index}`, id: `id${index}`, name: "한".repeat(100), priority: index }));
const restartSource = { ...restartCollection, packages: restartPackages };
const compactRestart = encodeRestartContext({ kind: "player" }, [restartSource], restartPackages);
assert.ok(Buffer.byteLength(JSON.stringify(compactRestart)) < 16 * 1024);
assert.equal("name" in compactRestart.extension.packages[0], false);
assert.equal("name" in compactRestart.automaticPackages[0], false);
const restoredRestart = decodeRestartContext(JSON.parse(JSON.stringify(compactRestart)), true);
assert.deepEqual(restoredRestart.extensions[0].packages, restartPackages.map(({ path, id, priority }) => ({ path, id, name: id, priority })));
assert.deepEqual(restoredRestart.automaticPackages, restoredRestart.extensions[0].packages);
assert.deepEqual(decodeRestartContext(encodeRestartContext({ kind: "player" }, [], []), true).automaticPackages, []);
assert.equal(decodeRestartContext(encodeRestartContext({ kind: "player" }, [], undefined), true).automaticPackages, undefined);
assert.equal(decodeRestartContext({ project: { kind: "player" }, extension: null, automaticPackages: [{ path: "", id: "a", priority: 0 }], restarted: true }, true), null);

const callbacks = [];
readDelay = 20;
globalThis.__recentReadDelay = readDelay;
globalThis.__recentStored = {
  launches: [{
    id: "persisted",
    project: { kind: "url", name: "Old", url: "HTTPS://EXAMPLE.test:443/game/../" },
    extension: null,
  }],
  extensions: [{ id: "bad", source: { kind: "url", name: "Bad", url: "file:///tmp/no" } }],
};
const history = new RecentSelectionHistory((state, warning) => callbacks.push({ state, warning }));
const queued = history.rememberProject(
  { kind: "url", name: "New", url: "https://example.test/" },
);
await history.ready;
await queued;
assert.deepEqual(history.state.projects.map(({ id, source }) => [id, source.name, source.url]), [["persisted", "New", "https://example.test/"]]);
assert.equal(history.state.extensions.length, 0);

const oldProject = { kind: "url", name: "Legacy project", url: "https://example.test/legacy/" };
const oldExtension = { kind: "url", name: "Legacy extension", url: "https://example.test/legacy-extension/" };
const otherExtension = { kind: "desktop", name: "Desktop extension", identity: "native-path:extension" };
const previousStored = globalThis.__recentStored;
globalThis.__recentStored = {
  launches: [
    { id: "legacy", project: oldProject, extension: oldExtension },
    { id: "duplicate", project: oldProject, extensions: [otherExtension] },
    { id: "other", project: { kind: "url", name: "Other", url: "https://example.test/other" }, extensions: [] },
  ],
  extensions: [{ id: "ext", source: oldExtension }],
};
const mixedHistory = new RecentSelectionHistory(() => {});
await mixedHistory.ready;
assert.deepEqual(mixedHistory.state.projects.map(({ id, source }) => [id, source.name]), [["legacy", "Legacy project"], ["other", "Other"]]);
assert.equal(mixedHistory.state.extensions[0].source.name, "Legacy extension");
assert.deepEqual(mixedHistory.state.launches.map(({ id, extensions }) => [id, extensions.map(({ name }) => name)]), [
  ["legacy", ["Legacy extension"]], ["duplicate", ["Desktop extension"]], ["other", []],
]);
await mixedHistory.rememberLaunch(oldProject, [oldExtension]);
assert.equal(mixedHistory.state.launches[0].id, "legacy");
assert.equal(mixedHistory.state.launches.length, 3);
await mixedHistory.rememberLaunch(oldProject, []);
assert.equal(mixedHistory.state.launches.length, 4);
await mixedHistory.rememberLaunch(oldProject, null);
assert.equal(mixedHistory.state.launches.length, 4);
await mixedHistory.rememberProject(oldProject);
assert.equal(mixedHistory.state.projects[0].id, "legacy");
assert.equal(mixedHistory.state.projects.length, 2);
const concurrentMixedHistory = new RecentSelectionHistory(() => {});
await concurrentMixedHistory.ready;
await Promise.all([
  mixedHistory.rememberExtension(otherExtension),
  concurrentMixedHistory.rememberProject(oldProject),
]);
assert.equal(globalThis.__recentStored.projects.length, 2);
assert.equal(globalThis.__recentStored.extensions[0].source.name, "Desktop extension");
await mixedHistory.forget("projects");
assert.equal(mixedHistory.state.projects.length, 0);
assert.equal(mixedHistory.state.launches.length, 4);
const clearedHistory = new RecentSelectionHistory(() => {});
await clearedHistory.ready;
assert.equal(clearedHistory.state.projects.length, 0);
assert.equal(clearedHistory.state.launches.length, 4);
const removedLaunchId = clearedHistory.state.launches[0].id;
await clearedHistory.forget("launches", removedLaunchId);
assert.equal(clearedHistory.state.launches.some(({ id }) => id === removedLaunchId), false);
await clearedHistory.forget("launches");
assert.equal(clearedHistory.state.launches.length, 0);
assert.equal(clearedHistory.state.extensions.length, 2);

const one = { id: "one", path: "one", name: "One", priority: 10 };
const two = { id: "two", path: "two", name: "Two", priority: 20 };
const collection = { ...oldExtension, packages: [one, two] };
const extra = { ...otherExtension, packages: [{ id: "three", name: "Three", path: "", priority: 30 }] };
await clearedHistory.rememberLaunch(oldProject, [collection, extra]);
const original = clearedHistory.state.launches[0];
await clearedHistory.rememberLaunch(oldProject, [{ ...collection, packages: [{ ...one, priority: 40 }, two] }, extra]);
await clearedHistory.rememberLaunch({ ...oldProject, url: "https://example.test/legacy" }, [extra, { ...collection, packages: [two, one] }]);
assert.equal(clearedHistory.state.launches.length, 2);
assert.equal(clearedHistory.state.projects.length, 1);
assert.equal(clearedHistory.state.launches[0].id, original.id);
globalThis.__recentStored = {
  ...clearedHistory.state,
  launches: [...clearedHistory.state.launches, { ...original, id: "older-copy" }],
};
const restored = new RecentSelectionHistory(() => {});
await restored.ready;
assert.deepEqual(restored.state.launches, clearedHistory.state.launches);
globalThis.__recentStored = previousStored;

globalThis.__recentReadFailure = true;
const readFailureCallbacks = [];
const readFailureHistory = new RecentSelectionHistory((state, warning) => readFailureCallbacks.push({ state, warning }));
await readFailureHistory.ready;
assert.deepEqual(readFailureHistory.state, { projects: [], extensions: [], launches: [] });
assert.equal(readFailureCallbacks.at(-1)?.warning, "Unable to restore recent selections.");
globalThis.__recentReadFailure = false;

const localHandle = (id) => ({
  kind: "directory",
  name: id,
  async getDirectoryHandle() {},
  async getFileHandle() {},
  async isSameEntry(other) { return other?.name === id; },
});
const firstLocal = { kind: "local", name: "First", handle: localHandle("same") };
await history.rememberExtension(firstLocal);
await history.rememberExtension({ kind: "local", name: "Renamed", handle: localHandle("same") });
assert.equal(history.state.extensions.length, 1);
assert.equal(history.state.extensions[0].source.name, "Renamed");
const extensionId = history.state.extensions[0].id;
assert.equal(extensionId.length > 0, true);

for (let index = 0; index < 12; index += 1) {
  await history.rememberExtension({ kind: "url", name: `Extension ${index}`, url: `https://example.test/${index}` });
}
assert.equal(history.state.extensions.length, 10);
assert.equal(history.state.extensions[0].source.name, "Extension 11");
await history.forget("extensions", extensionId);
assert.equal(history.state.extensions.some(({ id }) => id === extensionId), false);

writeDelay = 15;
globalThis.__recentWriteDelay = writeDelay;
const ordered = [0, 1, 2].map((index) => history.rememberExtension({
  kind: "desktop", name: `Native ${index}`, identity: `native-path:${index}`,
}));
await Promise.all(ordered);
assert.deepEqual(history.state.extensions.slice(0, 3).map(({ source }) => source.name), ["Native 2", "Native 1", "Native 0"]);
assert.equal(writes.length > 0, true);

failWrites = true;
globalThis.__recentFailWrites = true;
const beforeFailure = history.state;
const warningsBefore = callbacks.length;
await history.rememberExtension({ kind: "url", name: "Unsaved", url: "https://example.test/unsaved" });
assert.deepEqual(history.state, beforeFailure);
assert.equal(callbacks.slice(warningsBefore).some(({ warning }) => /could not be saved/.test(warning ?? "")), true);

failWrites = false;
globalThis.__recentFailWrites = false;
await history.forget("projects");
assert.equal(history.state.projects.length, 0);
assert.notEqual(history.state.extensions.length, 0);
await history.forget("extensions");
await history.forget("launches");
assert.deepEqual(history.state, { projects: [], extensions: [], launches: [] });

const zip = { kind: "zip", name: "Archive", id: "game-1" };
const otherZip = { kind: "zip", name: "Archive", id: "game-2" };
await history.rememberLaunch(zip, []);
await history.rememberLaunch({ ...zip, name: "Updated" }, []);
await history.rememberLaunch(otherZip, []);
assert.deepEqual(history.state.projects.map(entry => entry.source.id), ["game-2", "game-1"]);
assert.equal(history.state.launches.length, 2);
assert.equal(normalizeSources([zip]), null);
await history.forgetZip("game-1");
assert.deepEqual(history.state.projects.map(entry => entry.source.id), ["game-2"]);
assert.deepEqual(history.state.launches.map(entry => entry.project.id), ["game-2"]);

globalThis.__recentStored = { projects: [], extensions: [] };
const firstHistory = new RecentSelectionHistory(() => {});
const secondHistory = new RecentSelectionHistory(() => {});
await Promise.all([firstHistory.ready, secondHistory.ready]);
await Promise.all([
  firstHistory.rememberProject({ kind: "url", name: "Project", url: "https://example.test/project/" }),
  secondHistory.rememberExtension({ kind: "url", name: "Extension", url: "https://example.test/extension/" }),
]);
assert.equal(globalThis.__recentStored.projects.length, 1);
assert.equal(globalThis.__recentStored.extensions.length, 1);

const nativeValues = new Map();
let nativeReadDelay = 0;
let nativeReadFailure = false;
let forceCasConflict = false;
globalThis.__BRERA_DESKTOP_NONCE__ = "native-recent-test";
globalThis.breraDesktopBeginSettingsWriter = async (nonce) => {
  assert.equal(nonce, "native-recent-test");
  return 1;
};
globalThis.breraDesktopReadSettings = async (key, nonce) => {
  assert.equal(nonce, "native-recent-test");
  if (nativeReadDelay) await new Promise((resolve) => setTimeout(resolve, nativeReadDelay));
  if (nativeReadFailure) throw new Error("forced settings read failure");
  return nativeValues.get(key) ?? "";
};
globalThis.breraDesktopWriteSettings = async (key, value, _epoch, _sequence, nonce) => {
  assert.equal(nonce, "native-recent-test");
  nativeValues.set(key, value);
};
globalThis.breraDesktopCompareSettings = async (key, expected, next, _epoch, _sequence, nonce) => {
  assert.equal(nonce, "native-recent-test");
  if (forceCasConflict) {
    forceCasConflict = false;
    const current = nativeValues.get(key);
    const state = current ? JSON.parse(current) : { projects: [], extensions: [] };
    nativeValues.set(key, JSON.stringify({
      ...state,
      extensions: [{ id: "external", source: {
        kind: "url", name: "External", url: "https://example.test/external",
      } }],
    }));
    return false;
  }
  if ((nativeValues.get(key) ?? "") !== expected) return false;
  nativeValues.set(key, next);
  return true;
};
const nativeBundle = await import(`${pathToFileURL(nativeOutfile).href}?${Date.now()}`);
const { RecentSelectionHistory: NativeRecentSelectionHistory, flushSettingsWrites } = nativeBundle;
nativeValues.set("recent-selections", JSON.stringify({ projects: [], extensions: [] }));
const nativeFirst = new NativeRecentSelectionHistory(() => {});
const nativeSecond = new NativeRecentSelectionHistory(() => {});
await Promise.all([nativeFirst.ready, nativeSecond.ready]);
nativeReadDelay = 1;
await Promise.all([
  nativeFirst.rememberProject({ kind: "url", name: "Native project", url: "https://example.test/project" }),
  nativeSecond.rememberExtension({ kind: "url", name: "Native extension", url: "https://example.test/extension" }),
]);
let nativeState = JSON.parse(nativeValues.get("recent-selections"));
assert.equal(nativeState.projects.length, 1);
assert.equal(nativeState.extensions.length, 1);
forceCasConflict = true;
await nativeFirst.rememberProject({ kind: "url", name: "Rebased", url: "https://example.test/rebased" });
nativeState = JSON.parse(nativeValues.get("recent-selections"));
assert.equal(nativeState.projects[0].source.name, "Rebased");
assert.equal(nativeState.extensions[0].source.name, "External");
const nativeBeforeReadFailure = nativeFirst.state;
nativeReadFailure = true;
await nativeFirst.rememberExtension({ kind: "url", name: "Read failure", url: "https://example.test/read-failure" });
assert.deepEqual(nativeFirst.state, nativeBeforeReadFailure);
nativeReadFailure = false;
nativeReadDelay = 20;
const pendingNativeUpdate = nativeFirst.rememberExtension({
  kind: "url", name: "Flush wait", url: "https://example.test/flush-wait",
});
await new Promise((resolve) => setTimeout(resolve, 0));
await flushSettingsWrites();
nativeState = JSON.parse(nativeValues.get("recent-selections"));
assert.equal(nativeState.extensions[0].source.name, "Flush wait");
await pendingNativeUpdate;
await rm(directory, { recursive: true, force: true });
console.log("recent selection store ok");
