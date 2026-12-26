import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("memory-overlay-");
try {
const outfile = join(directory, "memory-overlay-test.mjs");
await build({
  stdin: {
    contents: `export * from "./web/runtime/project.ts"; export { ProjectMemoryOverlays, prepareMemoryWriteOverlayReplacement } from "./web/runtime/project-memory-overlay.ts"; export { snapshotReplayMemoryOverlay, restoreReplayMemoryOverlay } from "./web/runtime/replay.ts";`,
    resolveDir: process.cwd(),
    sourcefile: "memory-overlay-test-entry.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  outfile,
});

const {
  ProjectFileStore,
  ProjectMemoryOverlays,
  createMemoryOverlayBudget,
  createMemoryWriteOverlay,
  memoryOverlayUsage,
  prepareMemoryWriteOverlayReplacement,
  replaceMemoryWriteOverlay,
  snapshotReplayMemoryOverlay,
  restoreReplayMemoryOverlay,
} = await import(pathToFileURL(outfile).href);

const provider = {
  kind: "http",
  capabilities: { list: true, read: true, write: false, delete: false },
  identity: "memory-overlay-test",
  writable: false,
  async list() { return []; },
  async readFile() { return null; },
  async writeFile() {},
  async deleteFile() {},
};

const directoryFiles = new Map([
  ["resources/base.dat", Uint8Array.of(1)],
]);
const directoryProvider = {
  kind: "local",
  capabilities: { list: true, read: true, write: true, delete: true },
  identity: "memory-overlay-directory-test",
  writable: true,
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") return [{ path: "resources/base.dat", directory: false }];
    return [];
  },
  async readFile(path) { return directoryFiles.get(path)?.slice() ?? null; },
  async writeFile(path, data) { directoryFiles.set(path, data.slice()); },
  async deleteFile(path) { directoryFiles.delete(path); },
};

const directoryOverlay = createMemoryWriteOverlay();
const directoryStore = new ProjectFileStore(directoryProvider, () => true, directoryOverlay);
await assert.rejects(
  directoryStore.writeFile("resources", Uint8Array.of(9)),
  (error) => error?.name === "TypeMismatchError",
);
await assert.rejects(
  directoryStore.prepareWrite("resources").then((prepared) => directoryStore.writePreparedFile(Uint8Array.of(9), prepared)),
  (error) => error?.name === "TypeMismatchError",
);
await assert.rejects(
  directoryStore.deleteFile("resources"),
  (error) => error?.name === "TypeMismatchError",
);
assert.equal(directoryOverlay.files.has("resources"), false);
assert.equal(directoryOverlay.deleted.has("resources"), false);
await directoryStore.writeFile("resources/new.dat", Uint8Array.of(2));
assert.deepEqual(await directoryStore.readFile("resources/new.dat"), Uint8Array.of(2));
assert.deepEqual(await directoryStore.listFiles("resources", true), {
  paths: ["resources/base.dat", "resources/new.dat"],
  found: true,
});

const restoredFileOverlay = createMemoryWriteOverlay();
let restoredFileMemoryOnly = true;
restoreReplayMemoryOverlay(restoredFileOverlay, {
  files: [["resources", { path: "resources", data: Uint8Array.of(7) }]],
  deleted: [],
});
const restoredFileStore = new ProjectFileStore(directoryProvider, () => restoredFileMemoryOnly, restoredFileOverlay);
assert.deepEqual(await restoredFileStore.readFile("resources"), Uint8Array.of(7));
assert.equal(await restoredFileStore.readFile("resources/base.dat"), null);
assert.deepEqual(await restoredFileStore.listFiles("resources", true), { paths: [], found: false });
assert.deepEqual(await restoredFileStore.listFiles("", true), {
  paths: ["resources"],
  found: true,
});
await assert.rejects(
  restoredFileStore.writeFile("resources/base.dat", Uint8Array.of(8)),
  (error) => error?.name === "TypeMismatchError",
);
await assert.rejects(
  restoredFileStore.prepareWrite("resources/base.dat").then((prepared) => restoredFileStore.writePreparedFile(Uint8Array.of(8), prepared)),
  (error) => error?.name === "TypeMismatchError",
);
restoredFileMemoryOnly = false;
await assert.rejects(
  restoredFileStore.writeFile("resources/base.dat", Uint8Array.of(8)),
  (error) => error?.name === "TypeMismatchError",
);
await assert.rejects(
  restoredFileStore.prepareWrite("resources/base.dat").then((prepared) => restoredFileStore.writePreparedFile(Uint8Array.of(8), prepared)),
  (error) => error?.name === "TypeMismatchError",
);
await assert.rejects(
  restoredFileStore.deleteFile("resources/base.dat"),
  (error) => error?.name === "TypeMismatchError",
);
assert.deepEqual(directoryFiles.get("resources/base.dat"), Uint8Array.of(1));

const restoredDeletedOverlay = createMemoryWriteOverlay();
let restoredDeletedMemoryOnly = true;
restoreReplayMemoryOverlay(restoredDeletedOverlay, {
  files: [],
  deleted: ["resources"],
});
const restoredDeletedStore = new ProjectFileStore(directoryProvider, () => restoredDeletedMemoryOnly, restoredDeletedOverlay);
assert.equal(await restoredDeletedStore.readFile("resources/base.dat"), null);
assert.deepEqual(await restoredDeletedStore.listFiles("resources", true), { paths: [], found: false });
assert.deepEqual(await restoredDeletedStore.listFiles("", true), { paths: [], found: true });
restoredDeletedMemoryOnly = false;
await assert.rejects(
  restoredDeletedStore.writeFile("resources/base.dat", Uint8Array.of(8)),
  (error) => error?.name === "TypeMismatchError",
);
await assert.rejects(
  restoredDeletedStore.prepareWrite("resources/base.dat").then((prepared) => restoredDeletedStore.writePreparedFile(Uint8Array.of(8), prepared)),
  (error) => error?.name === "TypeMismatchError",
);
await assert.rejects(
  restoredDeletedStore.deleteFile("resources/base.dat"),
  (error) => error?.name === "TypeMismatchError",
);
assert.deepEqual(directoryFiles.get("resources/base.dat"), Uint8Array.of(1));

const nestedFiles = new Map([
  ["resources/base.dat", Uint8Array.of(1)],
  ["resources/sub/base.dat", Uint8Array.of(2)],
]);
const nestedProvider = {
  ...directoryProvider,
  identity: "memory-overlay-nested-directory-test",
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") return [
      { path: "resources/base.dat", directory: false },
      { path: "resources/sub", directory: true },
    ];
    if (path === "resources/sub") return [{ path: "resources/sub/base.dat", directory: false }];
    return [];
  },
  async readFile(path) { return nestedFiles.get(path)?.slice() ?? null; },
};
const nestedFileOverlay = createMemoryWriteOverlay();
restoreReplayMemoryOverlay(nestedFileOverlay, {
  files: [["resources/sub", { path: "resources/sub", data: Uint8Array.of(8) }]],
  deleted: [],
});
const nestedFileStore = new ProjectFileStore(nestedProvider, () => true, nestedFileOverlay);
assert.deepEqual(await nestedFileStore.readFile("resources/sub"), Uint8Array.of(8));
assert.equal(await nestedFileStore.readFile("resources/sub/base.dat"), null);
assert.deepEqual(await nestedFileStore.listFiles("", true), {
  paths: ["resources/base.dat", "resources/sub"],
  found: true,
});
assert.deepEqual(await nestedFileStore.listFiles("resources", true), {
  paths: ["resources/base.dat", "resources/sub"],
  found: true,
});

const nestedDeletedOverlay = createMemoryWriteOverlay();
restoreReplayMemoryOverlay(nestedDeletedOverlay, {
  files: [],
  deleted: ["resources/sub"],
});
const nestedDeletedStore = new ProjectFileStore(nestedProvider, () => true, nestedDeletedOverlay);
assert.equal(await nestedDeletedStore.readFile("resources/sub/base.dat"), null);
assert.deepEqual(await nestedDeletedStore.listFiles("", true), {
  paths: ["resources/base.dat"],
  found: true,
});
assert.deepEqual(await nestedDeletedStore.listFiles("resources", true), {
  paths: ["resources/base.dat"],
  found: true,
});

const aliasFiles = new Map([["İ.txt", Uint8Array.of(1)], ["i\u0307.txt", Uint8Array.of(2)], ["Alpha.txt", Uint8Array.of(3)], ["alpha.txt", Uint8Array.of(4)]]);
const aliasProvider = {
  ...provider,
  kind: "local",
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list(path) { return path ? [] : [...aliasFiles.keys()].map((entry) => ({ path: entry, directory: false })); },
  async readFile(path) { return aliasFiles.get(path)?.slice() ?? null; },
  async writeFile(path, data) { aliasFiles.set(path, data.slice()); },
  async deleteFile(path) { aliasFiles.delete(path); },
};
const aliasStore = new ProjectFileStore(aliasProvider, () => false);
await aliasStore.writeFile("İ.txt", Uint8Array.of(9));
assert.deepEqual(aliasFiles.get("i\u0307.txt"), Uint8Array.of(2));
await aliasStore.writeFile("alpha.txt", Uint8Array.of(8));
assert.equal(aliasFiles.has("Alpha.txt"), false);
assert.deepEqual(aliasFiles.get("alpha.txt"), Uint8Array.of(8));

const unicodeOverlay = createMemoryWriteOverlay();
const unicodeStore = new ProjectFileStore(provider, () => true, unicodeOverlay);
await unicodeStore.writeFile("İ.txt", Uint8Array.of(5));
await unicodeStore.writeFile("i\u0307.txt", Uint8Array.of(6));
assert.deepEqual(await unicodeStore.readFile("İ.txt"), Uint8Array.of(5));
assert.deepEqual(await unicodeStore.readFile("i\u0307.txt"), Uint8Array.of(6));
assert.equal(unicodeOverlay.files.size, 2);
restoreReplayMemoryOverlay(unicodeOverlay, { files: [["i\u0307.txt", { path: "İ.txt", data: Uint8Array.of(7) }]], deleted: [] });
assert.deepEqual(await unicodeStore.readFile("İ.txt"), Uint8Array.of(7));
assert.equal(await unicodeStore.readFile("i\u0307.txt"), null);

const tombstones = createMemoryWriteOverlay();
const tombstoneStore = new ProjectFileStore(provider, () => true, tombstones);
await tombstoneStore.deleteFile("sav/save00.sav");
await tombstoneStore.writeFile("sav", Uint8Array.of(42));
assert.deepEqual(await tombstoneStore.readFile("sav"), Uint8Array.of(42));
assert.equal(await tombstoneStore.readFile("sav/save00.sav"), null);

const deepPath = "a/".repeat(7999) + "a";
assert.equal(await new ProjectFileStore(provider, () => true).readFile(deepPath), null);
await new ProjectFileStore(provider, () => true).writeFile(deepPath, Uint8Array.of(3));

const budget = createMemoryOverlayBudget(5, 2);
const overlay = createMemoryWriteOverlay(budget);
let memoryOnly = true;
const store = new ProjectFileStore(provider, () => memoryOnly, overlay);
await store.writeFile("save.dat", Uint8Array.of(1, 2, 3));
assert.deepEqual([...await store.readFile("save.dat")], [1, 2, 3]);
assert.deepEqual(memoryOverlayUsage(overlay), { bytes: 3, entries: 1 });
assert.equal(budget.usedBytes, 3);
assert.equal(budget.usedEntries, 1);

const stagedFiles = new Map([["restored.dat", { path: "restored.dat", data: Uint8Array.of(4, 5, 6, 7) }]]);
const staged = prepareMemoryWriteOverlayReplacement(overlay, stagedFiles, new Set());
assert.equal(budget.usedBytes, 4);
assert.deepEqual([...await store.readFile("save.dat")], [1, 2, 3]);
assert.equal(await store.readFile("restored.dat"), null);
const sibling = new ProjectFileStore(provider, () => true, createMemoryWriteOverlay(budget));
await assert.rejects(sibling.writeFile("sibling.dat", Uint8Array.of(1, 2)), /overlay budget exceeds/);
staged.rollback();
assert.equal(budget.usedBytes, 3);
const accepted = prepareMemoryWriteOverlayReplacement(overlay, stagedFiles, new Set());
accepted.commit();
accepted.rollback();
assert.equal(budget.usedBytes, 4);
assert.deepEqual([...await store.readFile("restored.dat")], [4, 5, 6, 7]);
assert.equal(await store.readFile("save.dat"), null);
replaceMemoryWriteOverlay(overlay, new Map([["save.dat", { path: "save.dat", data: Uint8Array.of(1, 2, 3) }]]), new Set());

await store.writeFile("save.dat", Uint8Array.of(4));
assert.deepEqual([...await store.readFile("save.dat")], [4]);
assert.deepEqual(memoryOverlayUsage(overlay), { bytes: 1, entries: 1 });
assert.equal(budget.usedBytes, 1);
assert.equal(budget.usedEntries, 1);

await assert.rejects(
  store.writeFile("save.dat", Uint8Array.of(1, 2, 3, 4, 5, 6)),
  /memory-only overlay budget exceeds 5 bytes/,
);
assert.deepEqual([...await store.readFile("save.dat")], [4]);
assert.equal(budget.usedBytes, 1);

await store.writeFile("other.dat", Uint8Array.of(5));
await assert.rejects(
  store.writeFile("third.dat", Uint8Array.of(6)),
  /memory-only overlay budget exceeds 2 entries/,
);
assert.deepEqual([...await store.readFile("other.dat")], [5]);
assert.equal(budget.usedEntries, 2);

const beforeRestore = new Map(overlay.files);
const beforeDeleted = new Set(overlay.deleted);
await assert.rejects(
  Promise.resolve().then(() => replaceMemoryWriteOverlay(
    overlay,
    new Map([["too-large.dat", { path: "too-large.dat", data: Uint8Array.of(1, 2, 3, 4, 5, 6) }]]),
    new Set(),
  )),
  /memory-only overlay exceeds 512 MiB|memory-only overlay budget exceeds 5 bytes/,
);
assert.deepEqual([...overlay.files], [...beforeRestore]);
assert.deepEqual([...overlay.deleted], [...beforeDeleted]);

await store.deleteFile("save.dat");
assert.equal(await store.readFile("save.dat"), null);
assert.equal(budget.usedBytes, 1);
assert.equal(budget.usedEntries, 2);

memoryOnly = false;
await store.writeFile("other.dat", Uint8Array.of(7));
assert.equal(budget.usedBytes, 0);
assert.equal(budget.usedEntries, 1);
await store.deleteFile("save.dat");
assert.equal(budget.usedBytes, 0);
assert.equal(budget.usedEntries, 0);

const sharedBudget = createMemoryOverlayBudget(4, 3);
const first = createMemoryWriteOverlay(sharedBudget);
const second = createMemoryWriteOverlay(sharedBudget);
const firstStore = new ProjectFileStore(provider, () => true, first);
const secondStore = new ProjectFileStore(provider, () => true, second);
await firstStore.writeFile("first.dat", Uint8Array.of(1, 2));
await secondStore.writeFile("second.dat", Uint8Array.of(3, 4));
await assert.rejects(firstStore.writeFile("first.dat", Uint8Array.of(5, 6, 7)), /budget exceeds 4 bytes/);
assert.deepEqual(await firstStore.readFile("first.dat"), Uint8Array.of(1, 2));
const firstSnapshot = snapshotReplayMemoryOverlay(first);
replaceMemoryWriteOverlay(first, new Map(), new Set());
assert.equal(sharedBudget.usedBytes, 2);
await secondStore.writeFile("second.dat", Uint8Array.of(3, 4, 5));
assert.throws(() => restoreReplayMemoryOverlay(first, firstSnapshot), /budget exceeds 4 bytes/);
assert.equal(first.files.size, 0);
assert.equal(sharedBudget.usedBytes, 3);
assert.deepEqual(await secondStore.readFile("second.dat"), Uint8Array.of(3, 4, 5));
await secondStore.writeFile("second.dat", Uint8Array.of(3, 4));
restoreReplayMemoryOverlay(first, firstSnapshot);
assert.equal(sharedBudget.usedBytes, 4);
assert.equal(sharedBudget.usedEntries, 2);
assert.deepEqual(await firstStore.readFile("first.dat"), Uint8Array.of(1, 2));

const projects = new ProjectMemoryOverlays(sharedBudget);
const original = projects.prepare("game", false);
original.commit();
const shared = projects.prepare("game", false);
shared.abort();
assert.equal(shared.overlay, original.overlay);
const candidate = projects.prepare("game", true);
replaceMemoryWriteOverlay(second, new Map(), new Set());
await new ProjectFileStore(provider, () => true, candidate.overlay).writeFile("tmp.dat", Uint8Array.of(3));
candidate.abort();
candidate.abort();
assert.equal(sharedBudget.usedBytes, 2);
assert.equal(projects.prepare("game", false).overlay, original.overlay);
for (let i = 0; i < 4; i++) {
  const restart = projects.prepare("game", true);
  await new ProjectFileStore(provider, () => true, restart.overlay).writeFile("tmp.dat", Uint8Array.of(3));
  restart.commit();
  restart.abort();
  assert.equal(sharedBudget.usedBytes, 3);
  assert.equal(sharedBudget.usedEntries, 2);
}
projects.release("game");
projects.release("game");
assert.equal(sharedBudget.usedBytes, 2);
assert.equal(sharedBudget.usedEntries, 1);

function sigmaProvider(entries = []) {
  const files = new Map(entries.map(([path, value]) => [path, Uint8Array.of(value)]));
  return {
    ...provider,
    files,
    writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list(path) {
      const prefix = path ? `${path}/` : "";
      const result = new Map();
      for (const name of files.keys()) {
        if (!name.startsWith(prefix)) continue;
        const remaining = name.slice(prefix.length);
        const slash = remaining.indexOf("/");
        const child = prefix + (slash < 0 ? remaining : remaining.slice(0, slash));
        result.set(child, { path: child, directory: slash >= 0 });
      }
      return [...result.values()];
    },
    async readFile(path) { return files.get(path)?.slice() ?? null; },
    async writeFile(path, data) { files.set(path, data.slice()); },
    async deleteFile(path) { files.delete(path); },
  };
}

const sigmaBase = sigmaProvider([["Σ.txt", 1]]);
const sigmaOverlay = createMemoryWriteOverlay();
const sigmaMemory = new ProjectFileStore(sigmaBase, () => true, sigmaOverlay);
assert.deepEqual(await sigmaMemory.readFile("ς.txt"), Uint8Array.of(1));
await sigmaMemory.writeFile("ς.txt", Uint8Array.of(2));
assert.deepEqual(await sigmaMemory.readFile("Σ.txt"), Uint8Array.of(2));
assert.deepEqual(await sigmaMemory.readFile("ς.txt"), Uint8Array.of(2));
assert.deepEqual(await sigmaMemory.listFiles("", false), { paths: ["Σ.txt"], found: true });
const sigmaSnapshot = snapshotReplayMemoryOverlay(sigmaOverlay);
const sigmaRestoredOverlay = createMemoryWriteOverlay();
restoreReplayMemoryOverlay(sigmaRestoredOverlay, sigmaSnapshot);
const sigmaRestored = new ProjectFileStore(sigmaBase, () => true, sigmaRestoredOverlay);
assert.deepEqual(await sigmaRestored.readFile("ς.txt"), Uint8Array.of(2));
await sigmaMemory.deleteFile("ς.txt");
assert.equal(await sigmaMemory.readFile("Σ.txt"), null);
assert.equal(await sigmaMemory.readFile("ς.txt"), null);
await sigmaMemory.writeFile("ς.txt", Uint8Array.of(3));
assert.deepEqual(await sigmaMemory.readFile("Σ.txt"), Uint8Array.of(3));
assert.deepEqual(sigmaBase.files.get("Σ.txt"), Uint8Array.of(1));

const virtualSigma = new ProjectFileStore(sigmaProvider(), () => true);
await virtualSigma.writeFile("Σdir/first.dat", Uint8Array.of(4));
assert.deepEqual(await virtualSigma.readFile("ςdir/first.dat"), Uint8Array.of(4));
await virtualSigma.writeFile("ςdir/second.dat", Uint8Array.of(5));
assert.deepEqual(await virtualSigma.listFiles("ςdir", true), {
  paths: ["Σdir/first.dat", "Σdir/second.dat"], found: true,
});

const physicalSigmaDir = sigmaProvider([["Σdir/base.dat", 1]]);
const physicalSigmaMemory = new ProjectFileStore(physicalSigmaDir, () => true);
await physicalSigmaMemory.writeFile("ςdir/new.dat", Uint8Array.of(2));
assert.deepEqual(await physicalSigmaMemory.listFiles("ςdir", true), {
  paths: ["Σdir/base.dat", "Σdir/new.dat"], found: true,
});
assert.deepEqual(await physicalSigmaMemory.readFile("Σdir/new.dat"), Uint8Array.of(2));

const restoredDistinct = createMemoryWriteOverlay();
replaceMemoryWriteOverlay(restoredDistinct, new Map([
  ["ςdir/only.dat", { path: "ςdir/only.dat", data: Uint8Array.of(7) }],
]), new Set());
const distinctDirectoryStore = new ProjectFileStore(physicalSigmaDir, () => true, restoredDistinct);
assert.deepEqual(await distinctDirectoryStore.listFiles("ςdir", true), {
  paths: ["ςdir/only.dat"], found: true,
});
assert.deepEqual(await distinctDirectoryStore.listFiles("Σdir", true), {
  paths: ["Σdir/base.dat"], found: true,
});
await assert.rejects(distinctDirectoryStore.readFile("σdir/only.dat"), /ambiguous case-insensitive matches/);

const deepSigmaPrefix = "Σ/".repeat(7999);
const deepSigmaAlias = "ς/".repeat(7999);
const deepSigma = new ProjectFileStore(sigmaProvider(), () => true);
await deepSigma.writeFile(`${deepSigmaPrefix}first.dat`, Uint8Array.of(8));
assert.deepEqual(await deepSigma.readFile(`${deepSigmaAlias}first.dat`), Uint8Array.of(8));
await deepSigma.writeFile(`${deepSigmaAlias}second.dat`, Uint8Array.of(9));
assert.deepEqual(await deepSigma.readFile(`${deepSigmaPrefix}second.dat`), Uint8Array.of(9));
assert.deepEqual(await deepSigma.listFiles(deepSigmaAlias.slice(0, -1), true), {
  paths: [`${deepSigmaPrefix}first.dat`, `${deepSigmaPrefix}second.dat`], found: true,
});

const deepPhysicalBranch = sigmaProvider([["ς/physical.dat", 1]]);
const deepBranchOverlay = createMemoryWriteOverlay();
replaceMemoryWriteOverlay(deepBranchOverlay, new Map([
  [`${deepSigmaPrefix.toLowerCase()}shadow.dat`, { path: `${deepSigmaPrefix}shadow.dat`, data: Uint8Array.of(2) }],
]), new Set());
const deepBranches = new ProjectFileStore(deepPhysicalBranch, () => true, deepBranchOverlay);
assert.equal(await deepBranches.readFile(`ς/${deepSigmaAlias.slice(2)}shadow.dat`), null);
await deepBranches.writeFile(`ς/${deepSigmaAlias.slice(2)}new.dat`, Uint8Array.of(3));
assert.deepEqual(await deepBranches.readFile(`${deepSigmaPrefix}shadow.dat`), Uint8Array.of(2));
const deepNestedPhysical = sigmaProvider([["Σ/ς/physical.dat", 1]]);
const deepNestedBranches = new ProjectFileStore(deepNestedPhysical, () => true, deepBranchOverlay);
assert.equal(await deepNestedBranches.readFile(`${deepSigmaAlias}shadow.dat`), null);

const shallowBranchOverlay = createMemoryWriteOverlay();
replaceMemoryWriteOverlay(shallowBranchOverlay, new Map([
  ["ς/deep/target", { path: "ς/deep/target", data: Uint8Array.of(2) }],
]), new Set());
const shallowBranches = new ProjectFileStore(sigmaProvider([["Σ/physical.dat", 1]]), () => true, shallowBranchOverlay);
assert.equal(await shallowBranches.readFile("Σ/deep/target"), null);

const distinctSigma = sigmaProvider([["Σ.txt", 1], ["ς.txt", 2]]);
const distinctMemory = new ProjectFileStore(distinctSigma, () => true);
await distinctMemory.writeFile("ς.txt", Uint8Array.of(3));
assert.deepEqual(await distinctMemory.readFile("Σ.txt"), Uint8Array.of(1));
assert.deepEqual(await distinctMemory.readFile("ς.txt"), Uint8Array.of(3));
await assert.rejects(distinctMemory.readFile("σ.txt"), /ambiguous case-insensitive matches/);
const distinctPersistent = new ProjectFileStore(distinctSigma, () => false);
await distinctPersistent.writeFile("Σ.txt", Uint8Array.of(9));
assert.deepEqual(distinctSigma.files.get("Σ.txt"), Uint8Array.of(9));
assert.deepEqual(distinctSigma.files.get("ς.txt"), Uint8Array.of(2));
await assert.rejects(distinctPersistent.readFile("σ.txt"), /ambiguous case-insensitive matches/);
await distinctPersistent.deleteFile("Σ.txt");
assert.equal(distinctSigma.files.has("Σ.txt"), false);
assert.deepEqual(distinctSigma.files.get("ς.txt"), Uint8Array.of(2));

const singleSigma = sigmaProvider([["Σ.txt", 1]]);
const singlePersistent = new ProjectFileStore(singleSigma, () => false);
await singlePersistent.writeFile("ς.txt", Uint8Array.of(6));
assert.deepEqual([...singleSigma.files.keys()], ["Σ.txt"]);
assert.deepEqual(await singlePersistent.readFile("ς.txt"), Uint8Array.of(6));
await singlePersistent.deleteFile("ς.txt");
assert.equal(singleSigma.files.size, 0);

const contextualSigma = sigmaProvider([["ΟΣ.txt", 1]]);
const contextualStore = new ProjectFileStore(contextualSigma, () => true);
assert.deepEqual(await contextualStore.readFile("οσ.txt"), Uint8Array.of(1));
await contextualStore.writeFile("οσ.txt", Uint8Array.of(2));
assert.deepEqual(await contextualStore.readFile("ΟΣ.txt"), Uint8Array.of(2));

const changingSigma = sigmaProvider([["Σ.txt", 1]]);
const originalSigmaList = changingSigma.list;
let sigmaListings = 0;
changingSigma.list = async (path) => {
  if (++sigmaListings === 3) changingSigma.files.set("ς.txt", Uint8Array.of(1));
  return originalSigmaList.call(changingSigma, path);
};
const changingOverlay = createMemoryWriteOverlay();
const changingStore = new ProjectFileStore(changingSigma, () => true, changingOverlay);
const changingPrepared = await changingStore.prepareWrite("ς.txt");
assert.equal(await changingStore.writePreparedFile(Uint8Array.of(8), changingPrepared), false);
assert.equal(changingOverlay.files.size, 0);
assert.deepEqual(changingSigma.files.get("Σ.txt"), Uint8Array.of(1));
assert.deepEqual(changingSigma.files.get("ς.txt"), Uint8Array.of(1));

console.log("memory overlay checks passed");
} finally {
  await rm(directory, { recursive: true, force: true });
}
