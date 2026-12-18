import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-replay-resources-");
try {
  const output = join(directory, "fingerprint.mjs");
  await build({ stdin: { contents: 'export * from "./web/runtime/project-fingerprint.ts"; export { OverlayFileProvider, replayResourceInventoriesMatch } from "./web/runtime/provider.ts";', resolveDir: process.cwd() }, outfile: output, bundle: true, format: "esm", platform: "node" });
  const { OverlayFileProvider, replayResourceInventoriesMatch, runtimeProjectFingerprintWithInventory, runtimeReplayProjectFingerprint, runtimeResourceFingerprint } = await import(pathToFileURL(output));
  const bundle = { profile: "emuEe", sources: [{ path: "MAIN.ERB", text: "@SYSTEM_TITLE\nINPUT\n", layer: 0 }] };
  const reorderedBundle = { sources: [{ layer: 0, text: "@SYSTEM_TITLE\nINPUT\n", path: "MAIN.ERB" }], profile: "emuEe" };
  const resourceRevision = { revision: "resource-revision" };
  const bundleFingerprint = await runtimeResourceFingerprint(bundle, null, resourceRevision);
  assert.equal(await runtimeResourceFingerprint(reorderedBundle, null, resourceRevision), bundleFingerprint);
  assert.equal(await runtimeResourceFingerprint({ ...bundle, metadata: true, sources: [{ ...bundle.sources[0], origin: "ignored" }] }, null, resourceRevision), bundleFingerprint);
  assert.notEqual(await runtimeResourceFingerprint({ ...bundle, sources: [{ ...bundle.sources[0], text: "changed" }] }, null, resourceRevision), bundleFingerprint);
  const richBundle = {
    profile: "emuEe", sources: [{ path: "MAIN.ERB", text: "@MAIN", layer: 0 }],
    initialVariables: [{ name: "A", value: { type: "int", value: 2 }, indices: [0] }],
    characterTemplates: [{ no: 0, csvNo: 1, values: [{ name: "B", value: { type: "int", value: 3 } }] }],
    projectConfig: { foregroundColor: 0xff0000, fontName: "font", useRename: true },
    extendedData: { globalMaps: ["global"], staticXmls: ["static"] },
    dataFiles: [{ path: "CSV/A.CSV", text: "a", layer: 0 }],
    indexNames: [{ variable: "A", dimension: 0, name: "X", index: 0 }],
    renames: [{ key: "A", value: "B" }],
  };
  const richFingerprint = await runtimeResourceFingerprint(richBundle, null, resourceRevision);
  assert.notEqual(await runtimeResourceFingerprint({ ...richBundle, dataFiles: [{ ...richBundle.dataFiles[0], layer: 1 }] }, null, resourceRevision), richFingerprint);
  const extra = structuredClone(richBundle);
  extra.characterTemplates[0].values[0].value.metadata = "ignored";
  extra.projectConfig.metadata = "ignored";
  extra.extendedData.metadata = "ignored";
  extra.dataFiles[0].metadata = "ignored";
  assert.equal(await runtimeResourceFingerprint(extra, null, resourceRevision), richFingerprint);
  extra.characterTemplates[0].values[0].value.value = 4;
  assert.notEqual(await runtimeResourceFingerprint(extra, null, resourceRevision), richFingerprint);
  const bytes = (value) => new TextEncoder().encode(value);
  function provider(values) {
    const files = new Map(Object.entries(values).map(([path, value]) => [path, bytes(value)]));
    return {
      kind: "http", identity: `resource-test-${JSON.stringify(Object.keys(values))}`, writable: false,
      capabilities: { read: true, list: true, write: false, delete: false },
      async list(path) {
        const prefix = path ? `${path}/` : "";
        const result = new Map();
        for (const name of files.keys()) {
          if (!name.startsWith(prefix)) continue;
          const part = name.slice(prefix.length).split("/")[0];
          const child = `${prefix}${part}`;
          result.set(child, { path: child, directory: name !== child });
        }
        return [...result.values()];
      },
      async readFile(path) { return files.get(path)?.slice() ?? null; },
    };
  }
  const overlay = (files = [], deleted = []) => ({
    files: new Map(files.map(([path, value]) => [path.toLowerCase(), { path, data: bytes(value) }])),
    deleted: new Set(deleted.map((path) => path.toLowerCase())),
  });
  const fingerprint = async (base, current) =>
    (await runtimeReplayProjectFingerprint(bundle, base, null, current)).fingerprint;
  const red = provider({ "resources/Case.PNG": "red" });
  const blue = provider({ "resources/Case.PNG": "blue" });
  const empty = provider({});
  assert.equal(await fingerprint(red, overlay([["resources/Case.PNG", "red"]])), await fingerprint(red, overlay()));
  assert.equal(await fingerprint(red, overlay([["resources/Case.PNG", "blue"]])), await fingerprint(blue, overlay()));
  assert.notEqual(await fingerprint(red, overlay([["resources/Case.PNG", "blue"]])), await fingerprint(red, overlay()));
  assert.equal(await fingerprint(red, overlay([], ["RESOURCES/CASE.PNG"])), await fingerprint(empty, overlay()));
  assert.equal(await fingerprint(red, overlay([], ["resources"])), await fingerprint(empty, overlay()));
  assert.equal(await fingerprint(empty, overlay([["font/new.dat", "font"]])), await fingerprint(provider({ "font/new.dat": "font" }), overlay()));
  assert.equal(await fingerprint(empty, overlay([["sav/slot.sav", "save"]])), await fingerprint(empty, overlay()));
  const beforeRootChange = await runtimeReplayProjectFingerprint(bundle, red, null, overlay());
  const changedRoot = overlay();
  const rootIdentity = await runtimeReplayProjectFingerprint(bundle, red, null, changedRoot);
  changedRoot.deleted.add("resources");
  assert.equal(beforeRootChange.current(), true);
  assert.equal(rootIdentity.current(), false);

  let reads = 0;
  let currentBase = bytes("red");
  const changingBase = provider({ "resources/Case.PNG": "red" });
  changingBase.readFile = async () => { reads += 1; return currentBase.slice(); };
  const loaded = await runtimeProjectFingerprintWithInventory(bundle, changingBase, null);
  assert.equal((await runtimeProjectFingerprintWithInventory(reorderedBundle, changingBase, null, {}, loaded.inventory)).fingerprint, loaded.fingerprint);
  const twoSources = { ...bundle, sources: [...bundle.sources, { path: "SECOND.ERB", text: "RETURN", layer: 0 }] };
  assert.notEqual(await runtimeResourceFingerprint(twoSources, null, loaded.inventory), await runtimeResourceFingerprint({ ...twoSources, sources: twoSources.sources.toReversed() }, null, loaded.inventory));
  assert.equal(reads, 1);
  const unchanged = await runtimeReplayProjectFingerprint(bundle, changingBase, null, overlay(), {}, loaded.inventory, loaded.fingerprint);
  assert.equal(reads, 2, "fresh replay verification reads each unmasked resource once");
  assert.equal(unchanged.fingerprint, loaded.fingerprint);
  const override = overlay([["resources/Case.PNG", "blue"]]);
  const recorded = await runtimeReplayProjectFingerprint(bundle, changingBase, null, override, {}, loaded.inventory, loaded.fingerprint);
  currentBase = bytes("blue");
  const masked = await runtimeReplayProjectFingerprint(bundle, changingBase, null, override, {}, loaded.inventory, loaded.fingerprint);
  assert.equal(masked.fingerprint, recorded.fingerprint, "a changed base masked by the same overlay does not invalidate replay");
  await assert.rejects(
    () => runtimeReplayProjectFingerprint(bundle, changingBase, null, overlay(), {}, loaded.inventory, loaded.fingerprint),
    /resources changed/i,
    "an unmasked disk edit still requires reload",
  );
  const freshlyLoaded = await runtimeProjectFingerprintWithInventory(bundle, changingBase, null);
  const mask = { shadows: override.files, deleted: override.deleted };
  const unmasked = { shadows: new Set(), deleted: new Set() };
  assert.equal(replayResourceInventoriesMatch(loaded.inventory, freshlyLoaded.inventory, mask, mask), true);
  assert.equal(replayResourceInventoriesMatch(loaded.inventory, freshlyLoaded.inventory, mask, unmasked), false);
  assert.equal(replayResourceInventoriesMatch(loaded.inventory, freshlyLoaded.inventory, unmasked, mask), false);
  const moved = await runtimeReplayProjectFingerprint(bundle, changingBase, null, overlay(), {}, freshlyLoaded.inventory, freshlyLoaded.fingerprint);
  assert.equal(moved.fingerprint, recorded.fingerprint, "the same effective resource survives moving from overlay to a freshly loaded base");

  const fontBase = provider({ "font/project.ttf": "old" });
  const fontLoaded = await runtimeProjectFingerprintWithInventory(bundle, fontBase, null);
  const fontChanged = await runtimeProjectFingerprintWithInventory(bundle, provider({ "font/project.ttf": "new" }), null);
  const fontMask = { shadows: new Set(["font/project.ttf"]), deleted: new Set() };
  assert.equal(replayResourceInventoriesMatch(fontLoaded.inventory, fontChanged.inventory, fontMask, fontMask), false);
  await assert.rejects(
    () => runtimeReplayProjectFingerprint(bundle, fontBase, null, overlay([["font/project.ttf", "new"]]), {}, fontLoaded.inventory, fontLoaded.fingerprint),
    /resources changed/i,
    "an overlay font not loaded into FontFace cannot be declared verified",
  );

  const extensionBase = provider({ "resources/Case.PNG": "red" });
  let extensionBaseValue = bytes("red");
  extensionBase.readFile = async () => extensionBaseValue.slice();
  const extensionProvider = provider({ "resources/Case.PNG": "blue" });
  const composite = new OverlayFileProvider(extensionBase, extensionProvider, "fixture-extension");
  const selection = { extensions: [{ manifest: { id: "fixture-extension", priority: 1 }, packagePath: "extensions/fixture", provider: extensionProvider }] };
  const extensionLoaded = await runtimeProjectFingerprintWithInventory(bundle, composite, selection);
  extensionBaseValue = bytes("green");
  const extensionCurrent = await runtimeReplayProjectFingerprint(bundle, composite, selection, overlay(), {}, extensionLoaded.inventory, extensionLoaded.fingerprint);
  assert.equal(extensionCurrent.fingerprint, extensionLoaded.fingerprint, "an extension-hidden base edit does not change the effective identity");

  let release;
  let started;
  const startedRead = new Promise((resolve) => { started = resolve; });
  const delayed = provider({ "resources/Case.PNG": "red", "resources/Other.PNG": "other" });
  const read = delayed.readFile;
  delayed.readFile = async (path) => {
    started();
    await new Promise((resolve) => { release = resolve; });
    return read(path);
  };
  const changing = overlay([["resources/Case.PNG", "blue"]]);
  const pending = runtimeReplayProjectFingerprint(bundle, delayed, null, changing);
  await startedRead;
  changing.files.set("resources/case.png", { path: "resources/Case.PNG", data: bytes("green") });
  release();
  await assert.rejects(pending, /Memory-only resources changed/);
  console.log("replay resource identity ok");
} finally {
  await rm(directory, { recursive: true, force: true });
}
