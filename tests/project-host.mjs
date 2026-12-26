import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";

import { build } from "esbuild";

const outfile = "build/runtime/project-host-test.mjs";
await mkdir("build/runtime", { recursive: true });
await build({
  stdin: {
    contents: 'export * from "./web/runtime/project.ts"; export { wavDecodedSamples } from "./web/runtime/project-audio.ts"; export { providerResourceInventory } from "./web/runtime/provider.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "esm",
  platform: "browser",
  outfile,
});

const {
  ProjectHost,
  MAX_PROJECT_DIRECTORIES,
  MAX_PROJECT_FILES,
  MAX_PROJECT_SOURCE_BYTES,
  MAX_RESOURCE_FILES,
  createMemoryWriteOverlay,
  replaceMemoryWriteOverlay,
  encodedImageDimensions,
  spriteKey,
  scanProviderBundle,
  scanProviderBundleSnapshot,
  wavDecodedSamples,
  providerResourceInventory,
} =
  await import(`../${outfile}?${Date.now()}`);

assert.equal(spriteKey("Straße"), "STRAßE");
assert.equal(spriteKey("straße"), spriteKey("Straße"));
assert.notEqual(spriteKey("Straße"), spriteKey("STRASSE"));
assert.equal(spriteKey("ς"), spriteKey("σ"));
assert.equal(spriteKey("ſ"), spriteKey("S"));

{
  const entries = new Map([
    ["", [{ path: "assets", directory: true }]],
    ["assets", [{ path: "assets/faceς.png", directory: false }, { path: "assets/folder", directory: true }]],
  ]);
  let reads = 0;
  const host = new ProjectHost({
    kind: "http", identity: "existence-test", writable: false,
    async list(path) { return entries.get(path) ?? []; },
    async readFile() { reads++; throw new Error("file content must not be read"); },
  }, () => true);
  try {
    assert.equal(await host.fileExists("assets/faceσ.png"), true);
    assert.equal(await host.fileExists("assets/missing.png"), false);
    assert.equal(await host.fileExists("assets/folder"), false);
    assert.equal(reads, 0);
    await host.writeFile("assets/new.dat", Uint8Array.of(3));
    assert.equal(await host.fileExists("assets/new.dat"), true);
    await host.deleteFile("assets/new.dat");
    assert.equal(await host.fileExists("assets/new.dat"), false);
  } finally { host.dispose(); }
}

{
  let exists = true;
  let denied = false;
  let invalidations = 0;
  const host = new ProjectHost({
    kind: "http", identity: "fresh-existence-test", writable: false,
    invalidate() { invalidations++; },
    async list(path) { return path ? [] : [{ path: "large.bin", directory: false }]; },
    async readFile() { throw new Error("file content must not be read"); },
    async fileExists() {
      if (denied) throw new Error("HTTP 403 while checking large.bin");
      return exists;
    },
  }, () => false);
  try {
    assert.equal(await host.fileExists("large.bin"), true);
    exists = false;
    assert.equal(await host.fileExists("large.bin"), false);
    denied = true;
    await assert.rejects(host.fileExists("large.bin"), /HTTP 403/);
    assert.equal(invalidations, 0);
  } finally { host.dispose(); }
}

{
  const picture = "resources/faceς.png";
  const png = Uint8Array.from(Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAG0lEQVR4nGNYtfsMg6CS8X8GEQ2bhv////8HAEEyCIv96tmwAAAAAElFTkSuQmCC", "base64"));
  const csv = new TextEncoder().encode("Exact,faceς.png\nEquivalent,faceσ.png\n");
  const originalCreateImageBitmap = globalThis.createImageBitmap;
  globalThis.createImageBitmap = async () => ({ width: 2, height: 2, close() {} });
  const host = new ProjectHost({
    kind: "http", identity: "sprite-sigma-test", writable: false,
    async list(path) {
      if (!path) return [{ path: "resources", directory: true }];
      return path === "resources" ? ["resources/sprites.csv", picture].map((path) => ({ path, directory: false })) : [];
    },
    async readFile(path) { return path === picture ? png : path === "resources/sprites.csv" ? csv : null; },
  }, () => false);
  try {
    assert.equal(await host.spriteCreated("Exact"), true);
    assert.equal(await host.spriteCreated("Equivalent"), true);
  } finally {
    host.dispose();
    globalThis.createImageBitmap = originalCreateImageBitmap;
  }
}

assert.deepEqual(
  encodedImageDimensions(
    Uint8Array.from([
      0x52, 0x49, 0x46, 0x46, 17, 0, 0, 0, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50,
      0x38, 0x4c, 5, 0, 0, 0, 0x2f, 39, 0, 15, 0,
    ]),
  ),
  [40, 61],
);
assert.deepEqual(
  encodedImageDimensions(
    Uint8Array.from([
      0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48,
      0x44, 0x52, 0, 0, 1, 64, 0, 0, 0, 200,
    ]),
  ),
  [320, 200],
);
assert.equal(encodedImageDimensions(new Uint8Array([1, 2, 3])), null);
assert.equal(
  encodedImageDimensions(
    new TextEncoder().encode('<svg viewBox="0 0 1 1" width="100%" height="100%"></svg>'),
  ),
  null,
);
assert.equal(
  encodedImageDimensions(
    new TextEncoder().encode('<svg viewBox="0 0 1 1" style="width:100000px;height:100000px"></svg>'),
  ),
  null,
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<svg width="1000" viewBox="0 0 2 1"></svg>'),
  ),
  [1000, 500],
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<!-- <svg width="8193" height="8193"></svg> --><svg width="1000" height="1000"></svg>'),
  ),
  [1000, 1000],
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<svg data-width="1" data-height="1" width="1000" height="1000"></svg>'),
  ),
  [1000, 1000],
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<svg viewBox="0 0 1 2"></svg>'),
  ),
  [75, 150],
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<svg width="1" height="2"   ></svg>'),
  ),
  [1, 2],
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<svg WIDTH="1" HEIGHT="2"></svg>'),
  ),
  [300, 150],
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<svg ViewBox="0 0 1 2"></svg>'),
  ),
  [300, 150],
);
assert.deepEqual(
  encodedImageDimensions(
    new TextEncoder().encode('<svg width="10" height="10"><!-- <style>svg { width:1000px }</style> --></svg>'),
  ),
  [10, 10],
);
for (const source of [
  '<svg width="1" height="1"><animate attributeName="width" from="1000" to="1000" dur="10s"/></svg>',
  '<svg width="1" height="1"><set attributeName="height" to="1000"/></svg>',
  '<svg width="1" height="1"><animate attributeName="inline-size" to="1000"/></svg>',
  '<svg width="1" height="1"><animate attributeName="svg:width" to="1000"/></svg>',
  '<svg xmlns:s="http://www.w3.org/2000/svg" width="1" height="1"><s:animate attributeName="viewBox" values="0 0 1 1;0 0 1000 1000"/></svg>',
  '<svg id="root" width="1" height="1"><g><animate href="#root" attributeName="width" to="1000"/></g></svg>',
  '<svg id="root" xml:id="alias" width="1" height="1"><animate href="#alias" attributeName="width" to="1000"/></svg>',
  '<svg width="1" height="1"><animate href="#child" attributeName="width" to="1000"/></svg>',
  '<svg id="root" width="1" height="1"><animate href="#%72oot" attributeName="width" to="1000"/></svg>',
  '<svg id="root" width="1" height="1"><animate href="#child" xlink:href="#root" attributeName="width" to="1000"/></svg>',
  '<svg id="root" width="1" height="1"><animate href="#child" attributeName="width" to="1000"><set attributeName="href" to="#root"/></animate></svg>',
  '<svg id="root" width="1" height="1"><set attributeName="id" to="child"/></svg>',
  '<svg id="r&#111;ot" width="1" height="1"><animate href="#child" attributeName="width" to="1000"/></svg>',
  '<svg width="1" height="1"><animate attributeName="wi&#100;th" to="1000"/></svg>',
  '<svg xmlns:s="http://www.w3.org/2000/svg" width="1" height="1"><s:style>svg { width:1000px }</s:style></svg>',
  '<!DOCTYPE svg [<!ENTITY size "1000">]><svg width="&size;" height="1"/>',
  '<!DOCTYPE svg SYSTEM "data:application/xml,%3C!ENTITY%20size%20%221000%22%3E"><svg width="1" height="1"/>',
]) {
  assert.equal(encodedImageDimensions(new TextEncoder().encode(source)), null, source);
}
for (const source of [
  '<svg width="10" height="10"><animate attributeName="fill" to="red"/></svg>',
  '<svg width="10" height="10"><rect><animate attributeName="width" to="1000"/></rect></svg>',
  '<svg id="root" width="10" height="10"><animate href="#child" attributeName="width" to="1000"/><rect id="child" width="1" height="1"/></svg>',
  '<svg id="root" xmlns:xlink="http://www.w3.org/1999/xlink" width="10" height="10"><animate xlink:href="#child" attributeName="width" to="1000"/><rect id="child" width="1" height="1"/></svg>',
  '<!-- <?xml-stylesheet href="unsafe.css"?> --><svg width="10" height="10"/>',
  '<!DOCTYPE svg><svg width="10" height="10"/>',
  '<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd"><svg width="10" height="10"/>',
  '<svg width="10" height="10"><script><![CDATA[document.documentElement.setAttribute("width", "1000")]]></script></svg>',
]) {
  assert.deepEqual(encodedImageDimensions(new TextEncoder().encode(source)), [10, 10], source);
}
assert.equal(
  encodedImageDimensions(
    new TextEncoder().encode('<svg viewBox="0 0 1 1" style="w\\69 dth:100000px"></svg>'),
  ),
  null,
);
for (const style of [
  "width/**/:100000px",
  "w&#105;dth:100000px",
  "inline-size:100000px",
  "block-size:100000px",
  "all:initial",
]) {
  assert.equal(
    encodedImageDimensions(
      new TextEncoder().encode(`<svg viewBox="0 0 1 1" style="${style}"></svg>`),
    ),
    null,
    `unresolved SVG style must be rejected: ${style}`,
  );
}
assert.equal(
  encodedImageDimensions(
    new TextEncoder().encode(
      `<svg viewBox="0 0 1 1">${" ".repeat(64 * 1024)}<style>svg{width:100000px;height:100000px}</style></svg>`,
    ),
  ),
  null,
);
const writes = new Map();
const provider = {
  kind: "http",
  capabilities: { list: true, read: true, write: false, delete: false },
  identity: "test",
  writable: false,
  async list(path) {
    if (path === "") {
      return [
        { path: "dat", directory: true },
        { path: "debug", directory: true },
        { path: "font", directory: true },
        { path: "resources", directory: true },
        { path: "MAIN.ERB", directory: false },
        { path: "HOTKEY.ERB", directory: false },
        { path: "emuera.config", directory: false },
      ];
    }
    if (path === "debug") {
      return [{ path: "debug/debug.config", directory: false }];
    }
    if (path === "dat") {
      return [
        { path: "dat/chara_Disk.dat", directory: false },
        { path: "dat/nested", directory: true },
      ];
    }
    if (path === "dat/nested") {
      return [{ path: "dat/nested/chara_Deep.dat", directory: false }];
    }
    if (path === "font") {
      return [
        { path: "font/invalid.ttf", directory: false },
        { path: "font/nested", directory: true },
        { path: "font/project.otf", directory: false },
      ];
    }
    if (path === "font/nested") {
      return [{ path: "font/nested/second.ttf", directory: false }];
    }
    if (path === "resources") {
      return [
        { path: "resources/sprites.csv", directory: false },
        { path: "resources/face.png", directory: false },
      ];
    }
    return [];
  },
  async readFile(path) {
    return writes.get(path) ?? null;
  },
  async writeFile(path, data) {
    writes.set(path, data.slice());
  },
  async deleteFile(path) {
    writes.delete(path);
  },
};

writes.set("MAIN.ERB", new TextEncoder().encode("@SYSTEM_TITLE\nRETURN\n"));
writes.set("HOTKEY.ERB", new TextEncoder().encode("@HOTKEY(KEY)\nRETURN -1\n"));
writes.set("emuera.config", new TextEncoder().encode("Window width:800\n"));
writes.set(
  "debug/debug.config",
  new TextEncoder().encode("Debug window width:640\n"),
);
writes.set("font/invalid.ttf", new Uint8Array([0, 1, 2]));
writes.set("font/nested/second.ttf", testFont("Nested Face"));
writes.set("font/project.otf", testFont("Project Face", "Localized Face", "Legacy Face"));
const bundle = await scanProviderBundle(provider);
assert.deepEqual(
  bundle.sources.map(({ path }) => path),
  ["MAIN.ERB"],
);
assert.equal(bundle.hotkeySource?.path, "HOTKEY.ERB");
assert.deepEqual(
  bundle.dataFiles.map(({ path }) => path),
  ["emuera.config", "debug/debug.config"],
);

const standardFiles = new Map([
  ["ERB/MAIN.ERB", new TextEncoder().encode("@SYSTEM_TITLE\nRETURN\n")],
  ["CSV/GAMEBASE.CSV", new TextEncoder().encode("Code:fixture\n")],
  ["etc/OLD.ERB", new TextEncoder().encode("@OLD\nRETURN\n")],
]);
const standardProvider = {
  ...provider,
  async list(path) {
    if (path === "") {
      return [
        { path: "ERB", directory: true },
        { path: "CSV", directory: true },
        { path: "etc", directory: true },
      ];
    }
    if (path === "ERB") return [{ path: "ERB/MAIN.ERB", directory: false }];
    if (path === "CSV") return [{ path: "CSV/GAMEBASE.CSV", directory: false }];
    if (path === "etc") return [{ path: "etc/OLD.ERB", directory: false }];
    return [];
  },
  async readFile(path) {
    return standardFiles.get(path) ?? null;
  },
};
const standardBundle = await scanProviderBundle(standardProvider);
assert.deepEqual(
  standardBundle.sources.map(({ path }) => path),
  ["ERB/MAIN.ERB"],
);
assert.deepEqual(
  standardBundle.dataFiles.map(({ path }) => path),
  ["CSV/GAMEBASE.CSV"],
);

let activeReads = 0;
let maximumReads = 0;
const concurrentProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "ERB", directory: true }];
    if (path === "ERB") {
      return Array.from({ length: 40 }, (_, index) => ({
        path: `ERB/${index}.ERB`,
        directory: false,
      }));
    }
    return [];
  },
  async readFile() {
    activeReads += 1;
    maximumReads = Math.max(maximumReads, activeReads);
    await new Promise((resolve) => setTimeout(resolve, 5));
    activeReads -= 1;
    return new TextEncoder().encode("@TEST\nRETURN\n");
  },
};
assert.equal((await scanProviderBundle(concurrentProvider)).sources.length, 40);
assert.ok(maximumReads > 1);
assert.ok(maximumReads <= 16);

let activeLists = 0;
let maximumLists = 0;
let boundedReads = 0;
let maximumBoundedReads = 0;
const boundedTreeProvider = {
  ...provider,
  async list(path) {
    activeLists += 1;
    maximumLists = Math.max(maximumLists, activeLists);
    await new Promise((resolve) => setTimeout(resolve, 1));
    activeLists -= 1;
    if (path === "") {
      return [
        ...Array.from({ length: 32 }, (_, index) => ({
          path: `dir${index}`,
          directory: true,
        })),
        { path: "emuera.config", directory: false },
      ];
    }
    const depth = path.split("/").length;
    if (depth < 3) {
      return [
        { path: `${path}/next`, directory: true },
        { path: `${path}/main.erb`, directory: false },
      ];
    }
    return [{ path: `${path}/main.erb`, directory: false }];
  },
  async readFile(path) {
    if (path === "emuera.config") return new TextEncoder().encode("Search subfolders:YES\n");
    boundedReads += 1;
    maximumBoundedReads = Math.max(maximumBoundedReads, boundedReads);
    await new Promise((resolve) => setTimeout(resolve, 1));
    boundedReads -= 1;
    return new TextEncoder().encode("@TEST\nRETURN\n");
  },
};
const boundedBundle = await scanProviderBundle(boundedTreeProvider);
assert.equal(boundedBundle.sources.length, 96);
assert.ok(maximumLists <= 4);
assert.ok(maximumBoundedReads <= 16);

const progressEvents = [];
const progressBundle = await scanProviderBundle(concurrentProvider, {
  onProgress(progress) {
    progressEvents.push(progress);
  },
});
assert.equal(progressBundle.sources.length, 40);
assert.deepEqual(
  [...new Set(progressEvents.map(({ stage }) => stage))],
  ["index", "list", "read", "complete"],
);
const finalProgress = progressEvents.at(-1);
assert.equal(finalProgress.stage, "complete");
assert.equal(finalProgress.completedDirectories, 2);
assert.equal(finalProgress.discoveredFiles, 40);
assert.equal(finalProgress.completedFiles, 40);
assert.ok(finalProgress.processedBytes > 0);

const cancellation = new AbortController();
let cancelledReads = 0;
const cancellableProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "ERB", directory: true }];
    if (path === "ERB") {
      return Array.from({ length: 64 }, (_, index) => ({
        path: `ERB/${index}.ERB`,
        directory: false,
      }));
    }
    return [];
  },
  async readFile(path, signal) {
    cancelledReads += 1;
    await new Promise((resolve, reject) => {
      const timer = setTimeout(resolve, 100);
      signal?.addEventListener("abort", () => {
        clearTimeout(timer);
        reject(signal.reason);
      }, { once: true });
    });
    return new TextEncoder().encode(`@${path}\nRETURN\n`);
  },
};
const cancellationPromise = scanProviderBundle(cancellableProvider, {
  signal: cancellation.signal,
  onProgress(progress) {
    if (progress.discoveredFiles >= 17) cancellation.abort();
  },
});
await assert.rejects(cancellationPromise, (error) =>
  error?.name === "AbortError" || error === cancellation.signal.reason);
assert.ok(cancelledReads <= 16);

const stalledCancellation = new AbortController();
const stalledProvider = {
  ...cancellableProvider,
  async readFile() {
    return new Promise(() => {});
  },
};
const stalledScan = scanProviderBundle(stalledProvider, {
  signal: stalledCancellation.signal,
  onProgress(progress) {
    if (progress.discoveredFiles >= 17) stalledCancellation.abort();
  },
});
assert.equal(
  await Promise.race([
    stalledScan.then(() => false, () => true),
    new Promise((resolve) => setTimeout(() => resolve(false), 250)),
  ]),
  true,
);

const finishCancellation = new AbortController();
let finishReadStarted;
const finishReadReady = new Promise((resolve) => {
  finishReadStarted = resolve;
});
const finishCancellationProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "ERB", directory: true }];
    if (path === "ERB") return [{ path: "ERB/WAIT.ERB", directory: false }];
    return [];
  },
  async readFile() {
    finishReadStarted();
    return new Promise(() => {});
  },
};
const finishCancellationScan = scanProviderBundle(finishCancellationProvider, {
  signal: finishCancellation.signal,
});
await finishReadReady;
finishCancellation.abort();
assert.equal(
  await Promise.race([
    finishCancellationScan.then(() => "success", () => "error"),
    new Promise((resolve) => setTimeout(() => resolve("timeout"), 250)),
  ]),
  "error",
  "external cancellation must reach reads settling in finish",
);

const preAborted = new AbortController();
preAborted.abort(new DOMException("aborted", "AbortError"));
const preAbortedProgress = [];
await assert.rejects(
  scanProviderBundle(provider, {
    signal: preAborted.signal,
    onProgress: (progress) => preAbortedProgress.push(progress),
  }),
  (error) => error?.name === "AbortError",
);
assert.deepEqual(preAbortedProgress, []);

const lateProgressAbort = new AbortController();
const lateProgressEvents = [];
let emitLateProgress;
const lateProgressProvider = {
  ...provider,
  async loadProjectFiles(options) {
    options?.onProgress?.(1);
    emitLateProgress = () => options?.onProgress?.(2);
    await new Promise((resolve) => setTimeout(resolve, 20));
    emitLateProgress();
    return null;
  },
  async list() {
    return [];
  },
};
const lateProgressScan = scanProviderBundle(lateProgressProvider, {
  signal: lateProgressAbort.signal,
  onProgress: (progress) => lateProgressEvents.push(progress),
});
await new Promise((resolve) => setTimeout(resolve, 0));
lateProgressAbort.abort(new DOMException("aborted", "AbortError"));
await assert.rejects(lateProgressScan, (error) => error?.name === "AbortError");
const lateProgressCount = lateProgressEvents.length;
await new Promise((resolve) => setTimeout(resolve, 30));
assert.equal(lateProgressEvents.length, lateProgressCount);

const assetHeavyProvider = {
  ...provider,
  async list(path) {
    if (path !== "") return [];
    return [
      ...Array.from({ length: MAX_PROJECT_FILES + 1 }, (_, index) => ({
        path: `resources/${index}.png`,
        directory: false,
      })),
      { path: "MAIN.ERB", directory: false },
    ];
  },
  async readFile(path) {
    assert.equal(path, "MAIN.ERB");
    return new TextEncoder().encode("@TEST\nRETURN\n");
  },
};
assert.deepEqual(
  (await scanProviderBundle(assetHeavyProvider)).sources.map(({ path }) => path),
  ["MAIN.ERB"],
);

const delayedHotkeyProvider = {
  ...provider,
  async list(path) {
    if (path !== "") return [];
    return [
      { path: "hotkey.erb", directory: false },
      { path: "HOTKEY.ERB", directory: false },
    ];
  },
  async readFile(path) {
    if (path === "HOTKEY.ERB") {
      await new Promise((resolve) => setTimeout(resolve, 5));
    }
    return new TextEncoder().encode(`@${path}\nRETURN\n`);
  },
};
const delayedHotkeyBundle = await scanProviderBundle(delayedHotkeyProvider);
assert.equal(delayedHotkeyBundle.hotkeySource?.path, "HOTKEY.ERB");
assert.deepEqual(delayedHotkeyBundle.sources.map(({ path }) => path), []);

const tooManyFilesProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "ERB", directory: true }];
    if (path === "ERB") {
      return Array.from({ length: MAX_PROJECT_FILES + 1 }, (_, index) => ({
        path: `ERB/${index}.erb`,
        directory: false,
      }));
    }
    return [];
  },
};
await assert.rejects(
  scanProviderBundle(tooManyFilesProvider),
  new RegExp(`more than ${MAX_PROJECT_FILES} files`),
);

const tooManyDirectoriesProvider = {
  ...provider,
  async list(path) {
    if (path !== "") return [];
    return [
      { path: "emuera.config", directory: false },
      ...Array.from({ length: MAX_PROJECT_DIRECTORIES + 1 }, (_, index) => ({
        path: `dir${index}`,
        directory: true,
      })),
    ];
  },
  async readFile() {
    return new TextEncoder().encode("SearchSubdirectory:YES\n");
  },
};
await assert.rejects(
  scanProviderBundle(tooManyDirectoriesProvider),
  new RegExp(`more than ${MAX_PROJECT_DIRECTORIES} directories`),
);

const oversizedSourceProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "MAIN.ERB", directory: false }];
    return [];
  },
  async readFile() {
    return new Uint8Array(MAX_PROJECT_SOURCE_BYTES + 1);
  },
};
await assert.rejects(
  scanProviderBundle(oversizedSourceProvider),
  new RegExp(`project source exceeds ${MAX_PROJECT_SOURCE_BYTES} bytes`),
);

let indexedListCalls = 0;
const indexedFiles = new Map([
  ["ERB/MAIN.ERB", new TextEncoder().encode("@SYSTEM_TITLE\nRETURN\n")],
  ["CSV/GAMEBASE.CSV", new TextEncoder().encode("Code:indexed\n")],
  ["ROOT.ERB", new TextEncoder().encode("@ROOT\nRETURN\n")],
  ["etc/IGNORED.ERB", new TextEncoder().encode("@IGNORED\nRETURN\n")],
  ["sav/IGNORED.ERB", new TextEncoder().encode("@SAVE\nRETURN\n")],
]);
const indexedProvider = {
  ...provider,
  async list() {
    indexedListCalls += 1;
    return [];
  },
  async listProjectFiles() {
    return [...indexedFiles.keys()];
  },
  async readFile(path) {
    return indexedFiles.get(path) ?? null;
  },
};
const indexedBundle = await scanProviderBundle(indexedProvider);
assert.equal(indexedListCalls, 0);
assert.deepEqual(
  indexedBundle.sources.map(({ path }) => path),
  ["ERB/MAIN.ERB", "ROOT.ERB"],
);
assert.deepEqual(
  indexedBundle.dataFiles.map(({ path }) => path),
  ["CSV/GAMEBASE.CSV"],
);
const indexedProgress = [];
await scanProviderBundle(indexedProvider, { onProgress: (progress) => indexedProgress.push(progress) });
assert.deepEqual(
  [...new Set(indexedProgress.map(({ stage }) => stage))],
  ["index", "read", "complete"],
);
assert.equal(indexedProgress.at(-1).completedFiles, 3);

const indexedAssetHeavyProvider = {
  ...indexedProvider,
  async listProjectFiles() {
    return [
      ...Array.from({ length: MAX_PROJECT_FILES + 1 }, (_value, index) => `resources/${index}.png`),
      "ERB/MAIN.ERB",
    ];
  },
  async readFile(path) {
    assert.equal(path, "ERB/MAIN.ERB");
    return new TextEncoder().encode("@SYSTEM_TITLE\nRETURN\n");
  },
};
assert.deepEqual(
  (await scanProviderBundle(indexedAssetHeavyProvider)).sources.map(({ path }) => path),
  ["ERB/MAIN.ERB"],
);

let packedListCalls = 0;
let packedReadCalls = 0;
const packedProvider = {
  ...provider,
  async list() {
    packedListCalls += 1;
    return [];
  },
  async listProjectFiles() {
    packedListCalls += 1;
    return [];
  },
  async loadProjectFiles(options) {
    options?.onProgress?.(123);
    return [...indexedFiles].map(([path, data]) => ({ path, data }));
  },
  async readFile() {
    packedReadCalls += 1;
    return null;
  },
};
const packedBundle = await scanProviderBundle(packedProvider);
assert.equal(packedListCalls, 0);
assert.equal(packedReadCalls, 0);
assert.deepEqual(
  packedBundle.sources.map(({ path }) => path),
  ["ERB/MAIN.ERB", "ROOT.ERB"],
);
assert.deepEqual(
  packedBundle.dataFiles.map(({ path }) => path),
  ["CSV/GAMEBASE.CSV"],
);
const packedProgress = [];
await scanProviderBundle(packedProvider, { onProgress: (progress) => packedProgress.push(progress) });
assert.deepEqual(
  [...new Set(packedProgress.map(({ stage }) => stage))],
  ["index", "packed", "complete"],
);
assert.equal(packedProgress.at(-1).completedFiles, 3);
assert.equal(packedProgress.at(-1).processedBytes, 123);

const policyFiles = new Map([
  ["CSV/default.config", new TextEncoder().encode("Search subfolders:YES\n")],
  ["CSV/_DEFAULT.CONFIG", new TextEncoder().encode("Search subfolders:NO\n")],
  ["CSV/fixed.config", new TextEncoder().encode("Sort filenames:YES\n")],
  ["CSV/_FIXED.CONFIG", new TextEncoder().encode("Sort filenames:NO\n")],
  ["emuera.config", new TextEncoder().encode("Search subfolders:YES\n")],
  ["ERB/Z.ERB", new TextEncoder().encode("@Z\nRETURN\n")],
  ["ERB/sub/INNER.ERB", new TextEncoder().encode("@INNER\nRETURN\n")],
  ["ERB/A.ERB", new TextEncoder().encode("@A\nRETURN\n")],
  ["ERB/deep/INDEX.ERD", new TextEncoder().encode("INDEX\n")],
  ["ERB/deep/DEEP.ERB", new TextEncoder().encode("@DEEP\nRETURN\n")],
  ["CSV/GAMEBASE.CSV", new TextEncoder().encode("Code:policy\n")],
  ["CSV/nested/DEEP.CSV", new TextEncoder().encode("deep,data\n")],
  ["CSV/addons/VarExtPatch.csv", new TextEncoder().encode("SAVE_MAPS,addon\n")],
  ["CSV/addons/OTHER.csv", new TextEncoder().encode("ignored,data\n")],
]);
const policyPaths = [...policyFiles.keys()];
const policyIndexedProvider = {
  ...indexedProvider,
  async listProjectFiles() {
    return policyPaths;
  },
  async readFile(path) {
    return policyFiles.get(path) ?? null;
  },
};
const policyIndexedBundle = await scanProviderBundle(policyIndexedProvider);
assert.deepEqual(
  policyIndexedBundle.sources.map(({ path }) => path),
  ["ERB/Z.ERB", "ERB/sub/INNER.ERB", "ERB/A.ERB", "ERB/deep/DEEP.ERB"],
  "indexed scans must apply config layers before filtering and preserve index order when sorting is disabled",
);
assert.deepEqual(
  policyIndexedBundle.dataFiles.map(({ path }) => path),
  ["CSV/_DEFAULT.CONFIG", "CSV/_FIXED.CONFIG", "emuera.config", "ERB/deep/INDEX.ERD", "CSV/GAMEBASE.CSV", "CSV/nested/DEEP.CSV", "CSV/addons/VarExtPatch.csv", "CSV/addons/OTHER.csv"],
);
const canonicalConfigFiles = new Map([
  ["CSV/default.config", new TextEncoder().encode("Search subfolders:YES\n")],
  ["CSV/_DEFAULT.CONFIG", new TextEncoder().encode("Search subfolders:NO\n")],
  ["ERB/MAIN.ERB", new TextEncoder().encode("@MAIN\nRETURN\n")],
  ["ERB/nested/INNER.ERB", new TextEncoder().encode("@INNER\nRETURN\n")],
]);
const canonicalConfigPaths = [...canonicalConfigFiles.keys()];
const canonicalConfigIndexedProvider = {
  ...indexedProvider,
  async listProjectFiles() { return canonicalConfigPaths; },
  async readFile(path) { return canonicalConfigFiles.get(path) ?? null; },
};
assert.deepEqual(
  (await scanProviderBundle(canonicalConfigIndexedProvider)).sources.map(({ path }) => path),
  ["ERB/MAIN.ERB"],
  "canonical CSV config paths must override legacy fallbacks before nested-file filtering",
);
const fallbackConfigFiles = new Map(canonicalConfigFiles);
fallbackConfigFiles.delete("CSV/_DEFAULT.CONFIG");
const fallbackConfigIndexedProvider = {
  ...canonicalConfigIndexedProvider,
  async listProjectFiles() { return [...fallbackConfigFiles.keys()]; },
  async readFile(path) { return fallbackConfigFiles.get(path) ?? null; },
};
assert.deepEqual(
  (await scanProviderBundle(fallbackConfigIndexedProvider)).sources.map(({ path }) => path),
  ["ERB/MAIN.ERB", "ERB/nested/INNER.ERB"],
  "legacy CSV config paths must remain usable when the canonical file is absent",
);
const policyPackedProvider = {
  ...packedProvider,
  async loadProjectFiles() {
    return policyPaths.map((path) => ({ path, data: policyFiles.get(path) }));
  },
};
assert.deepEqual(
  (await scanProviderBundle(policyPackedProvider)).sources.map(({ path }) => path),
  ["ERB/Z.ERB", "ERB/sub/INNER.ERB", "ERB/A.ERB", "ERB/deep/DEEP.ERB"],
  "packed scans must apply config layers before filtering and preserve pack order when sorting is disabled",
);
const sortedPolicyFiles = new Map(policyFiles);
sortedPolicyFiles.set("emuera.config", new TextEncoder().encode("Search subfolders:YES\nSort filenames:YES\n"));
sortedPolicyFiles.set("CSV/_FIXED.CONFIG", new TextEncoder().encode("Sort filenames:YES\n"));
const sortedPolicyProvider = {
  ...policyIndexedProvider,
  async readFile(path) {
    return sortedPolicyFiles.get(path) ?? null;
  },
};
assert.deepEqual(
  (await scanProviderBundle(sortedPolicyProvider)).sources.map(({ path }) => path),
  ["ERB/A.ERB", "ERB/Z.ERB", "ERB/deep/DEEP.ERB", "ERB/sub/INNER.ERB"],
  "SortWithFilename must visit sorted files before sorted subdirectories in each directory",
);

const walkTree = new Map([
  ["", [
    { path: "ERB", directory: true },
    { path: "CSV", directory: true },
    { path: "emuera.config", directory: false },
  ]],
  ["ERB", [
    { path: "ERB/Z.ERB", directory: false },
    { path: "ERB/sub", directory: true },
    { path: "ERB/A.ERB", directory: false },
    { path: "ERB/deep", directory: true },
  ]],
  ["ERB/sub", [{ path: "ERB/sub/INNER.ERB", directory: false }]],
  ["ERB/deep", [
    { path: "ERB/deep/INDEX.ERD", directory: false },
    { path: "ERB/deep/DEEP.ERB", directory: false },
  ]],
  ["CSV", [
    { path: "CSV/_DEFAULT.CONFIG", directory: false },
    { path: "CSV/nested", directory: true },
    { path: "CSV/addons", directory: true },
    { path: "CSV/GAMEBASE.CSV", directory: false },
  ]],
  ["CSV/nested", [{ path: "CSV/nested/DEEP.CSV", directory: false }]],
  ["CSV/addons", [
    { path: "CSV/addons/VarExtPatch.csv", directory: false },
    { path: "CSV/addons/OTHER.csv", directory: false },
  ]],
]);
const walkProvider = {
  ...provider,
  async list(path) {
    return walkTree.get(path) ?? [];
  },
  async readFile(path) {
    if (path === "emuera.config") return new TextEncoder().encode("Sort filenames:YES\n");
    return policyFiles.get(path) ?? null;
  },
};
const walkPolicyBundle = await scanProviderBundle(walkProvider);
assert.deepEqual(
  walkPolicyBundle.sources.map(({ path }) => path),
  ["ERB/A.ERB", "ERB/Z.ERB"],
  "walk scans must apply SearchSubdirectory before descending while retaining direct ERB files",
);
assert.deepEqual(
  walkPolicyBundle.dataFiles.map(({ path }) => path),
  ["emuera.config", "CSV/_DEFAULT.CONFIG", "CSV/GAMEBASE.CSV", "CSV/addons/VarExtPatch.csv", "ERB/deep/INDEX.ERD"],
  "walk scans must keep recursive ERD and VarExt loading while excluding ordinary nested CSV files",
);

const recursiveWalkProvider = {
  ...walkProvider,
  async readFile(path) {
    if (path === "emuera.config") return new TextEncoder().encode("Search subfolders:YES\n");
    return walkProvider.readFile(path);
  },
};
assert.deepEqual(
  (await scanProviderBundle(recursiveWalkProvider)).sources.map(({ path }) => path),
  ["ERB/deep/DEEP.ERB", "ERB/sub/INNER.ERB", "ERB/A.ERB", "ERB/Z.ERB"],
  "recursive discovery must use ordinal directory and file order",
);

const caseDistinctScanFiles = new Map([
  ["Foo/ALPHA.ERB", new TextEncoder().encode("@ALPHA\nPRINTL upper\nRETURN\n")],
  ["foo/BETA.ERB", new TextEncoder().encode("@BETA\nPRINTL lower\nRETURN\n")],
  ["Emuera.config", new TextEncoder().encode("Search subfolders:YES\n")],
]);
const caseDistinctScanReads = [];
const caseDistinctScanTree = new Map([
  ["", [
    { path: "Foo", directory: true },
    { path: "foo", directory: true },
    { path: "Emuera.config", directory: false },
  ]],
  ["Foo", [{ path: "Foo/ALPHA.ERB", directory: false }]],
  ["foo", [{ path: "foo/BETA.ERB", directory: false }]],
]);
const caseDistinctScanProvider = {
  ...provider,
  async list(path) {
    return caseDistinctScanTree.get(path) ?? [];
  },
  async readFile(path) {
    caseDistinctScanReads.push(path);
    return caseDistinctScanFiles.get(path) ?? null;
  },
};
const caseDistinctScanBundle = await scanProviderBundle(caseDistinctScanProvider);
assert.deepEqual(
  caseDistinctScanBundle.sources.map(({ path }) => path),
  ["Foo/ALPHA.ERB", "foo/BETA.ERB"],
  "scans must keep case-distinct directories separate",
);
assert.equal(caseDistinctScanReads.filter((path) => path === "Emuera.config").length, 1);
assert.deepEqual([...new Set(caseDistinctScanReads)].sort(), ["Emuera.config", "Foo/ALPHA.ERB", "foo/BETA.ERB"].sort());

const initialInventoryRaceFiles = new Map([
  ["ERB/MAIN.ERB", new TextEncoder().encode("@MAIN\nRETURN\n")],
]);
let raceAdded = false;
const raceProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "ERB", directory: true }];
    if (path === "ERB") return [...initialInventoryRaceFiles.keys()].map((entry) => ({ path: entry, directory: false }));
    return [];
  },
  async readFile(path) {
    const data = initialInventoryRaceFiles.get(path) ?? null;
    if (data && !raceAdded) {
      raceAdded = true;
      initialInventoryRaceFiles.set("ERB/ADDED.ERB", new TextEncoder().encode("@ADDED\nRETURN\n"));
    }
    return data;
  },
};
const raceScan = await scanProviderBundleSnapshot(raceProvider);
const afterRaceScan = await scanProviderBundleSnapshot(raceProvider);
assert.notEqual(raceScan.inventory, afterRaceScan.inventory);
assert.deepEqual(afterRaceScan.bundle.sources.map(({ path }) => path), ["ERB/ADDED.ERB", "ERB/MAIN.ERB"]);
assert.deepEqual(afterRaceScan.receipt.files.map(({ path }) => path), ["ERB/ADDED.ERB", "ERB/MAIN.ERB"],
  "scan receipts must preserve the paths used by source verification");

for (const order of [
  ["resources/SPRITE.PNG", "resources/sprite.png"],
  ["resources/sprite.png", "resources/SPRITE.PNG"],
]) {
  const equalAliasBytes = (left, right) =>
    left.length === right.length && left.every((value, index) => value === right[index]);
  const aliasFiles = new Map([
    ["resources/SPRITE.PNG", Uint8Array.of(1)],
    ["resources/sprite.png", Uint8Array.of(2)],
  ]);
  const reads = [];
  const aliasProvider = {
    ...provider,
    writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") return order.map((entry) => ({ path: entry, directory: false }));
      return [];
    },
    async readFile(path) {
      reads.push(path);
      return aliasFiles.get(path)?.slice() ?? null;
    },
    async writeFileIfUnchanged(path, data, expected) {
      const current = aliasFiles.get(path);
      if (!current || !equalAliasBytes(current, expected)) return false;
      aliasFiles.set(path, data.slice());
      return true;
    },
    async deleteFile(path) {
      aliasFiles.delete(path);
    },
    async deleteFileIfUnchanged(path, expected) {
      const current = aliasFiles.get(path);
      if (!current || !equalAliasBytes(current, expected)) return false;
      aliasFiles.delete(path);
      return true;
    },
  };
  const aliasHost = new ProjectHost(aliasProvider, () => false);
  assert.deepEqual(await aliasHost.readFile("resources/SPRITE.PNG"), Uint8Array.of(1));
  assert.deepEqual(await aliasHost.readFile("resources/sprite.png"), Uint8Array.of(2));
  assert.deepEqual(
    reads,
    ["resources/SPRITE.PNG", "resources/sprite.png"],
    "exact-case resource paths must win over aliases",
  );
  reads.length = 0;
  await aliasHost.listFiles("resources", false);
  assert.deepEqual(await aliasHost.readFile("resources/sprite.png"), Uint8Array.of(2));
  assert.deepEqual(reads, ["resources/sprite.png"], "inventory caches must not override exact-case resolution");
  reads.length = 0;
  assert.equal(
    await aliasHost.writePreparedFile(Uint8Array.of(3), await aliasHost.prepareWrite("resources/sprite.png")),
    true,
  );
  assert.deepEqual([...aliasFiles.keys()], ["resources/sprite.png"], "conditional writes must remove stale aliases");
  aliasHost.dispose();
}
for (const operation of ["write", "conditional-write", "delete"]) {
  const files = new Map([
    ["resources/SPRITE.PNG", Uint8Array.of(1)],
    ["resources/sprite.png", Uint8Array.of(2)],
    ["resources/Sprite.png", Uint8Array.of(8)],
  ]);
  const cleanupError = new Error("alias cleanup failed");
  const host = new ProjectHost({
    ...provider,
    writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list(path) {
      if (!path) return [{ path: "resources", directory: true }];
      return [...files.keys()].map((path) => ({ path, directory: false }));
    },
    async readFile(path) { return files.get(path)?.slice() ?? null; },
    async writeFile(path, data) { files.set(path, data.slice()); },
    async writeFileIfUnchanged(path, data, expected) {
      const current = files.get(path);
      if (!current || !current.every((value, index) => value === expected[index]) || current.length !== expected.length) return false;
      files.set(path, data.slice());
      return true;
    },
    async deleteFile(path) {
      if (path === "resources/SPRITE.PNG") throw cleanupError;
      files.delete(path);
    },
    async deleteFileIfUnchanged(path, expected) {
      if (path === "resources/SPRITE.PNG") throw cleanupError;
      const current = files.get(path);
      if (!current || current.length !== expected.length || current.some((value, index) => value !== expected[index])) return false;
      files.delete(path);
      return true;
    },
  }, () => false);
  try {
    assert.deepEqual(await host.readFile("resources/SPRITE.PNG"), Uint8Array.of(1));
    assert.deepEqual(await host.readFile("resources/sprite.png"), Uint8Array.of(2));
    const mutation = operation === "write"
      ? host.writeFile("resources/sprite.png", Uint8Array.of(3))
      : operation === "conditional-write"
        ? host.writePreparedFile(Uint8Array.of(3), await host.prepareWrite("resources/sprite.png"))
        : host.deleteFile("resources/sprite.png");
    await assert.rejects(mutation, (error) => error === cleanupError || error.cause === cleanupError);
    assert.equal(files.has("resources/Sprite.png"), false, "one alias failure must not skip the remaining deletions");
    assert.deepEqual(await host.readFile("resources/SPRITE.PNG"), Uint8Array.of(1));
    assert.deepEqual(
      await host.readFile("resources/sprite.png"),
      Uint8Array.of(operation === "delete" ? 1 : 3),
      "failed alias cleanup must reflect the surviving physical paths without a rescan",
    );
  } finally { host.dispose(); }
}
const ambiguousAliasHost = new ProjectHost({
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") return [
      { path: "resources/SPRITE.PNG", directory: false },
      { path: "resources/sprite.png", directory: false },
    ];
    return [];
  },
  async readFile() {
    return Uint8Array.of(1);
  },
}, () => false);
await assert.rejects(
  ambiguousAliasHost.readFile("resources/Sprite.PnG"),
  /ambiguous case-insensitive matches/,
);
ambiguousAliasHost.dispose();

const nestedAliasFiles = new Map([
  ["Foo/A.ERB", Uint8Array.of(1)],
  ["foo/A.ERB", Uint8Array.of(2)],
]);
const nestedAliasReads = [];
const nestedAliasHost = new ProjectHost({
  ...provider,
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list(path) {
    if (path === "") return [
      { path: "Foo", directory: true },
      { path: "foo", directory: true },
    ];
    if (path === "Foo" || path === "foo") return [{ path: `${path}/A.ERB`, directory: false }];
    return [];
  },
  async readFile(path) {
    nestedAliasReads.push(path);
    return nestedAliasFiles.get(path)?.slice() ?? null;
  },
  async writeFile(path, data) {
    nestedAliasFiles.set(path, data.slice());
  },
}, () => false);
await nestedAliasHost.listFiles("Foo", false);
assert.deepEqual(await nestedAliasHost.readFile("Foo/A.ERB"), Uint8Array.of(1));
assert.deepEqual(await nestedAliasHost.readFile("foo/A.ERB"), Uint8Array.of(2));
assert.deepEqual(
  nestedAliasReads,
  ["Foo/A.ERB", "foo/A.ERB"],
  "leaf caches must retain the selected parent directory",
);
nestedAliasReads.length = 0;
await nestedAliasHost.writeFile("Foo/A.ERB", Uint8Array.of(3));
assert.deepEqual(await nestedAliasHost.readFile("foo/A.ERB"), Uint8Array.of(2));
assert.deepEqual(await nestedAliasHost.readFile("Foo/A.ERB"), Uint8Array.of(3));
nestedAliasHost.dispose();

const scanFailureController = new AbortController();
let scanFailureStarted;
let scanHangStarted;
let scanHangAborted = false;
const scanFailureReady = new Promise((resolve) => { scanFailureStarted = resolve; });
const scanHangReady = new Promise((resolve) => { scanHangStarted = resolve; });
const scanFailureProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "ERB", directory: true }];
    if (path === "ERB") return [
      { path: "ERB/FAIL.ERB", directory: false },
      { path: "ERB/HANG.ERB", directory: false },
    ];
    return [];
  },
  async readFile(path, signal) {
    if (path === "ERB/FAIL.ERB") {
      scanFailureStarted();
      await Promise.resolve();
      throw new Error("synthetic scan read failure");
    }
    scanHangStarted();
    return new Promise((_resolve, reject) => {
      signal.addEventListener("abort", () => {
        scanHangAborted = true;
        reject(signal.reason);
      }, { once: true });
    });
  },
};
let scanFailureError;
const scanFailure = scanProviderBundleSnapshot(scanFailureProvider, {
  captureInventory: false,
  signal: scanFailureController.signal,
}).catch((error) => {
  scanFailureError = error;
});
await Promise.all([scanFailureReady, scanHangReady]);
const scanFailureOutcome = await Promise.race([
  scanFailure.then(() => "settled"),
  new Promise((resolve) => setTimeout(() => resolve("timeout"), 100)),
]);
if (scanFailureOutcome === "timeout") {
  scanFailureController.abort(new Error("scan failure regression timeout"));
}
await scanFailure;
assert.equal(scanFailureOutcome, "settled", "scan failures must cancel in-flight reads");
assert.equal(scanHangAborted, true, "scan failure cancellation must release pending reads");
assert.equal(scanFailureError?.message, "synthetic scan read failure");

const failedPackProgress = [];
const failedPackProvider = {
  ...provider,
  async loadProjectFiles(options) {
    options?.onProgress?.(1);
    return null;
  },
  async listProjectFiles(options) {
    options?.onProgress?.(1);
    return null;
  },
  async list() {
    return [];
  },
};
await scanProviderBundle(failedPackProvider, {
  onProgress: (progress) => failedPackProgress.push(progress),
});
assert.deepEqual(
  [...new Set(failedPackProgress.map(({ stage }) => stage))],
  ["index", "packed", "list", "complete"],
);

const packedAssetHeavyProvider = {
  ...packedProvider,
  async loadProjectFiles() {
    return [
      ...Array.from({ length: MAX_PROJECT_FILES + 1 }, (_value, index) => ({
        path: `resources/${index}.png`,
        data: Uint8Array.of(index & 0xff),
      })),
      {
        path: "ERB/MAIN.ERB",
        data: new TextEncoder().encode("@SYSTEM_TITLE\nRETURN\n"),
      },
    ];
  },
};
assert.deepEqual(
  (await scanProviderBundle(packedAssetHeavyProvider)).sources.map(({ path }) => path),
  ["ERB/MAIN.ERB"],
);

const fontHost = new ProjectHost(provider, () => true);
const originalDocument = globalThis.document;
const originalFontFace = globalThis.FontFace;
const addedFonts = new Set();
class TestFontFace {
  constructor(family, source) {
    this.family = family;
    this.source = source;
  }

  async load() {
    return this;
  }
}
Object.defineProperty(globalThis, "FontFace", {
  configurable: true,
  value: TestFontFace,
});
Object.defineProperty(globalThis, "document", {
  configurable: true,
  value: {
    fonts: {
      add: (face) => addedFonts.add(face),
      delete: (face) => addedFonts.delete(face),
      check: () => true,
    },
  },
});
assert.equal(await fontHost.loadFonts(), 2);
assert.equal(fontHost.fontAvailable("Project Face"), true);
assert.equal(fontHost.fontAvailable("Localized Face"), true);
assert.equal(fontHost.fontAvailable("Legacy Face"), true);
assert.equal(fontHost.fontAvailable("Nested Face"), true);
const originalFontCanvas = globalThis.OffscreenCanvas;
globalThis.OffscreenCanvas = class { getContext() { return {}; } };
const fontInt = (value) => ({ type: "int", value });
const fontStr = (value) => ({ type: "string", value });
assert.equal(await fontHost.graphics("create", [fontInt(7), fontInt(16), fontInt(16)]), 1);
assert.equal(await fontHost.graphics("setFont", [fontInt(7), fontStr("localized face"), fontInt(16), fontInt(0)]), 1);
assert.equal(await fontHost.graphics("getFont", [fontInt(7)]), "localized face");
globalThis.OffscreenCanvas = originalFontCanvas;
assert.equal(addedFonts.size, 4);
const oldFontFaces = new Set(addedFonts);
const stagedFonts = await fontHost.prepareResourceReload();
assert.deepEqual(addedFonts, oldFontFaces);
stagedFonts.rollback();
assert.deepEqual(addedFonts, oldFontFaces);
const committedFonts = await fontHost.prepareResourceReload();
assert.deepEqual(addedFonts, oldFontFaces);
assert.equal(committedFonts.commit(), true);
assert.equal(addedFonts.size, 4);
assert.ok([...addedFonts].every((face) => !oldFontFaces.has(face)));
fontHost.dispose();
assert.equal(addedFonts.size, 0);

const aliasLimitHost = new ProjectHost({
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "font", directory: true }];
    return path === "font" ? [
      { path: "font/aliases.ttf", directory: false },
      { path: "font/later.ttf", directory: false },
    ] : [];
  },
  async readFile(path) {
    if (path === "font/aliases.ttf") return testFont(...Array.from({ length: 513 }, (_, index) => `Family ${index}`));
    return path === "font/later.ttf" ? testFont("Later Family", "Later Alias") : null;
  },
}, () => true);
assert.equal(await aliasLimitHost.loadFonts(), 2);
assert.equal(addedFonts.size, 514);
assert.ok([...addedFonts].some((face) => face.family === "Later Family"));
aliasLimitHost.dispose();
assert.equal(addedFonts.size, 0);

class RejectBrokenFontFace extends TestFontFace {
  async load() {
    if (this.family.startsWith("Broken ")) throw new Error("invalid font");
    return this;
  }
}
Object.defineProperty(globalThis, "FontFace", {
  configurable: true,
  value: RejectBrokenFontFace,
});
for (const [count, size] of [[513, 0], [17, 16 * 1024 * 1024]]) {
  const header = testFont(...Array.from({ length: count }, (_, index) => `Broken ${index}`));
  const broken = new Uint8Array(Math.max(size, header.length));
  broken.set(header);
  const rejectedAliasHost = new ProjectHost({
    ...provider,
    async list(path) {
      if (path === "") return [{ path: "font", directory: true }];
      return path === "font" ? [
        { path: "font/broken.ttf", directory: false },
        { path: "font/valid.ttf", directory: false },
      ] : [];
    },
    async readFile(path) {
      if (path === "font/broken.ttf") return broken;
      return path === "font/valid.ttf" ? testFont("Valid Family", "Valid Alias") : null;
    },
  }, () => true);
  assert.equal(await rejectedAliasHost.loadFonts(), 1);
  assert.deepEqual([...addedFonts].map((face) => face.family), ["Valid Family", "Valid Alias"]);
  rejectedAliasHost.dispose();
  assert.equal(addedFonts.size, 0);
}
Object.defineProperty(globalThis, "FontFace", {
  configurable: true,
  value: TestFontFace,
});

const assetFiles = new Map([
  ["resources/sprites.csv", new TextEncoder().encode("Visible,face.png,0,0,1,1\n")],
  ["resources/face.png", Uint8Array.from([137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1])],
  ["resources/cache/hidden.csv", new TextEncoder().encode("Hidden,face.png,0,0,1,1\n")],
  ["RESOURCES/other.txt", Uint8Array.of(2)],
  ["font/project.ttf", testFont("Inventory Face")],
]);
let hideFontListing = false;
let holdFontRead = false;
let releaseFontRead;
const assetProvider = {
  ...provider,
  async list(path) {
    if (path === "") return ["resources", "RESOURCES", "font"].map((path) => ({ path, directory: true }));
    if (path === "resources") return [
      { path: "resources/sprites.csv", directory: false },
      { path: "resources/face.png", directory: false },
      { path: "resources/cache", directory: true },
    ];
    if (path === "resources/cache") return [{ path: "resources/cache/hidden.csv", directory: false }];
    if (path === "RESOURCES") return [{ path: "RESOURCES/other.txt", directory: false }];
    if (path === "font" && !hideFontListing) return [{ path: "font/project.ttf", directory: false }];
    return [];
  },
  async readFile(path) {
    if (path === "font/project.ttf" && holdFontRead) {
      holdFontRead = false;
      await new Promise((resolve) => { releaseFontRead = resolve; });
    }
    return assetFiles.get(path)?.slice() ?? null;
  },
};
const assetInventory = await providerResourceInventory(assetProvider);
const assetHost = new ProjectHost(assetProvider, () => true);
const assetPaths = (await assetHost.listFiles("resources", true, undefined, undefined, true)).paths;
assert.ok(assetPaths.includes("resources/sprites.csv"));
assert.ok(!assetPaths.includes("resources/cache/hidden.csv"));
assert.ok((await assetHost.listFiles("resources", true)).paths.includes("resources/cache/hidden.csv"));
const assetReload = await assetHost.prepareResourceReload(undefined, assetInventory);
assert.equal(assetReload.commit(), true, "case-distinct resource roots must not conflict");
const publishedAssetFaces = new Set(addedFonts);
holdFontRead = true;
const pendingAssetReload = assetHost.prepareResourceReload(undefined, assetInventory);
while (!releaseFontRead) await new Promise((resolve) => setTimeout(resolve, 0));
assert.deepEqual(addedFonts, publishedAssetFaces);
releaseFontRead();
const heldAssetReload = await pendingAssetReload;
assert.deepEqual(addedFonts, publishedAssetFaces);
heldAssetReload.rollback();
assert.deepEqual(addedFonts, publishedAssetFaces);
hideFontListing = true;
const missingFontReload = await assetHost.prepareResourceReload(undefined, assetInventory);
assert.equal(missingFontReload.commit(), false, "font listings must match the admitted inventory");
assert.equal(assetHost.fontAvailable("Inventory Face"), true);
assetHost.dispose();
assert.equal(addedFonts.size, 0);

const unboundedFontProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "font", directory: true }];
    if (path === "font") {
      return Array.from({ length: 257 }, (_value, index) => ({
        path: `font/${index}`,
        directory: true,
      }));
    }
    return [];
  },
};
await assert.rejects(
  new ProjectHost(unboundedFontProvider, () => true).loadFonts(),
  /resource inventory exceeds 256 directories/,
);

const tooManyFontsProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "font", directory: true }];
    if (path === "font") {
      return Array.from({ length: 129 }, (_value, index) => ({
        path: `font/${index}.ttf`,
        directory: false,
      }));
    }
    return [];
  },
  async readFile() {
    return testFont("Too Many Fonts");
  },
};
await assert.rejects(
  new ProjectHost(tooManyFontsProvider, () => true).loadFonts(),
  /more than 128 font files/,
);

let finishFontLoad;
class DeferredFontFace extends TestFontFace {
  load() {
    return new Promise((resolve) => {
      finishFontLoad = () => resolve(this);
    });
  }
}
Object.defineProperty(globalThis, "FontFace", {
  configurable: true,
  value: DeferredFontFace,
});
const lateFontHost = new ProjectHost(provider, () => true);
const lateFontLoad = lateFontHost.loadFonts();
let lateFontSettled = false;
void lateFontLoad.then(() => { lateFontSettled = true; });
while (!finishFontLoad) await new Promise((resolve) => setTimeout(resolve, 0));
lateFontHost.dispose();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(lateFontSettled, true);
finishFontLoad();
assert.equal(await lateFontLoad, 0);
assert.equal(addedFonts.size, 0);

finishFontLoad = undefined;
const parsingFontHost = new ProjectHost(provider, () => true);
const parsingCancellation = new AbortController();
const parsingFontLoad = parsingFontHost.loadFonts(parsingCancellation.signal);
const parsingReason = new Error("font parsing cancelled");
const parsingRejection = assert.rejects(parsingFontLoad, (error) => error === parsingReason);
while (!finishFontLoad) await new Promise((resolve) => setTimeout(resolve, 0));
parsingCancellation.abort(parsingReason);
await parsingRejection;
finishFontLoad();
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(addedFonts.size, 0);
parsingFontHost.dispose();

let fontListSignal;
const fontCancellationProvider = {
  ...provider,
  async list(path, signal) {
    if (path === "") return [{ path: "font", directory: true }];
    if (path === "font") {
      fontListSignal = signal;
      await new Promise((_resolve, reject) => {
        signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
      });
    }
    return [];
  },
};
const fontCancellationHost = new ProjectHost(fontCancellationProvider, () => true);
const fontCancellation = new AbortController();
const fontLoad = fontCancellationHost.loadFonts(fontCancellation.signal);
while (!fontListSignal) await new Promise((resolve) => setTimeout(resolve, 0));
const fontCancellationReason = new Error("font load cancelled");
fontCancellation.abort(fontCancellationReason);
await assert.rejects(fontLoad, (error) => error === fontCancellationReason);
fontCancellationHost.dispose();

fontListSignal = undefined;
const disposedFontHost = new ProjectHost(fontCancellationProvider, () => true);
const disposedFontLoad = disposedFontHost.loadFonts();
while (!fontListSignal) await new Promise((resolve) => setTimeout(resolve, 0));
disposedFontHost.dispose();
assert.equal(await disposedFontLoad, 0);
assert.equal(fontListSignal.aborted, true);

let projectListSignal;
const listCancellationProvider = {
  ...provider,
  async list(path, signal) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") {
      projectListSignal = signal;
      await new Promise((_resolve, reject) => {
        signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
      });
    }
    return [];
  },
};
const listCancellationHost = new ProjectHost(listCancellationProvider, () => false);
const listCancellation = new AbortController();
const listFiles = listCancellationHost.listFiles("resources", true, undefined, listCancellation.signal);
while (!projectListSignal) await new Promise((resolve) => setTimeout(resolve, 0));
const listCancellationReason = new Error("project listing cancelled");
listCancellation.abort(listCancellationReason);
await assert.rejects(listFiles, (error) => error === listCancellationReason);
listCancellationHost.dispose();

let fileReadSignal;
const readCancellationProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "dat", directory: true }];
    if (path === "dat") return [{ path: "dat/file.dat", directory: false }];
    return [];
  },
  async readFile(_path, signal) {
    fileReadSignal = signal;
    await new Promise((_resolve, reject) => {
      signal?.addEventListener("abort", () => reject(signal.reason), { once: true });
    });
    return null;
  },
};
const readCancellationHost = new ProjectHost(readCancellationProvider, () => false);
const readCancellation = new AbortController();
const readFile = readCancellationHost.readFile("dat/file.dat", readCancellation.signal);
while (!fileReadSignal) await new Promise((resolve) => setTimeout(resolve, 0));
const readCancellationReason = new Error("file read cancelled");
readCancellation.abort(readCancellationReason);
await assert.rejects(readFile, (error) => error === readCancellationReason);
readCancellationHost.dispose();

Object.defineProperty(globalThis, "FontFace", {
  configurable: true,
  value: originalFontFace,
});
Object.defineProperty(globalThis, "document", {
  configurable: true,
  value: originalDocument,
});
const host = new ProjectHost(provider, () => true);
const spriteSource = " Face ,face.png,1,2,10,20,-3,4\nSized,face.png,1,2,20,10,-3,4,160,40,30\nSizedOrigin,face.png,1,2,20,10,0,0,160,40,30\n Walk ,ANIME,32,48\n Walk ,face.png,1,2,10,20,3,4,160,40,30\nBroken,missing.png\nOutside,face.png,50,0,10,10\n";
writes.set("resources/sprites.csv", new TextEncoder().encode(spriteSource));
writes.set("resources/face.png", new Uint8Array([1, 2, 3]));
const originalCreateImageBitmap = globalThis.createImageBitmap;
const originalOffscreenCanvas = globalThis.OffscreenCanvas;
const originalPath2D = globalThis.Path2D;
if (!globalThis.Path2D) globalThis.Path2D = class { rect() {} };
let closedBitmaps = 0;
let drawnRegion = null;
let filledRegion = null;
let fillStyle = null;
let strokeStyle = null;
let lineWidth = null;
let lineDash = null;
let lineCap = null;
let triangleCaps = 0;
let imageDataQueue = [];
let putPixels = null;
let sampledPixel = null;
let drawnText = null;
let outlinedText = null;
let canvasFont = null;
let transforms = [];
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({
    width: 40,
    height: 30,
    close() {
      closedBitmaps += 1;
    },
  }),
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: class {
    constructor(width, height) {
      this.width = width;
      this.height = height;
    }

    getContext(type) {
      if (type !== "2d") return null;
      let composite = "source-over";
      const savedComposite = [];
      return {
        canvas: this,
        set globalCompositeOperation(value) { composite = value; },
        set fillStyle(value) {
          fillStyle = value;
        },
        set strokeStyle(value) {
          strokeStyle = value;
        },
        set lineWidth(value) {
          lineWidth = value;
        },
        set lineCap(value) {
          lineCap = value;
        },
        set font(value) {
          canvasFont = value;
        },
        set textBaseline(_value) {},
        save() { savedComposite.push(composite); },
        restore() { composite = savedComposite.pop() ?? composite; },
        getTransform() { return { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 }; },
        setTransform() {},
        transform() {},
        resetTransform() {},
        clearRect() {},
        translate(x, y) {
          transforms.push(["translate", x, y]);
        },
        rotate(angle) {
          transforms.push(["rotate", angle]);
        },
        fillRect(...values) {
          filledRegion = values;
        },
        beginPath() {},
        rect() {},
        clip() {},
        closePath() {
          triangleCaps += 1;
        },
        fill() {},
        setLineDash(value) {
          lineDash = [...value];
        },
        moveTo() {},
        lineTo() {},
        stroke() {},
        fillText(...values) {
          drawnText = values;
        },
        strokeText(...values) {
          outlinedText = values;
        },
        measureText() {
          return {
            width: 48.75,
            fontBoundingBoxAscent: 15,
            fontBoundingBoxDescent: 5,
            actualBoundingBoxAscent: 14,
            actualBoundingBoxDescent: 4,
          };
        },
        drawImage(...values) {
          if (composite !== "copy") drawnRegion = values.slice(1);
        },
        getImageData(x, y) {
          sampledPixel = [x, y];
          if (imageDataQueue.length) return imageDataQueue.shift();
          return { data: new Uint8ClampedArray([0x12, 0x34, 0x56, 0x78]) };
        },
        putImageData(image, x, y) {
          putPixels = { data: [...image.data], x, y };
        },
      };
    }

    async convertToBlob() {
      return new Blob([new Uint8Array([1])], { type: "image/png" });
    }
  },
});
const testOffscreenCanvas = globalThis.OffscreenCanvas;
const pngWithDimensions = (width, height) => {
  const data = new Uint8Array(24);
  data.set([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);
  const view = new DataView(data.buffer);
  view.setUint32(16, width);
  view.setUint32(20, height);
  return data;
};
const webpWithDimensions = (width, height) => {
  const data = new Uint8Array(30);
  data.set([0x52, 0x49, 0x46, 0x46, 22, 0, 0, 0, 0x57, 0x45, 0x42, 0x50]);
  data.set([0x56, 0x50, 0x38, 0x58], 12);
  const view = new DataView(data.buffer);
  view.setUint32(16, 10, true);
  const encodedWidth = width - 1;
  const encodedHeight = height - 1;
  data.set([encodedWidth & 0xff, encodedWidth >>> 8, encodedWidth >>> 16], 24);
  data.set([encodedHeight & 0xff, encodedHeight >>> 8, encodedHeight >>> 16], 27);
  return data;
};
const imageDecoder = globalThis.createImageBitmap ?? (async () => ({
  width: 40,
  height: 30,
  close() {},
}));
let imageDecodeCalls = 0;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async (...args) => {
    imageDecodeCalls += 1;
    return imageDecoder(...args);
  },
});
{
  const files = new Map([
    ["resources/sprites.csv", new TextEncoder().encode("cached,source.png\n")],
    ["resources/source.png", pngWithDimensions(40, 30)],
  ]);
  const cacheHost = new ProjectHost({
    ...provider,
    async list(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") return [...files.keys()].map(path => ({ path, directory: false }));
      return [];
    },
    async readFile(path) { return files.get(path) ?? null; },
  }, () => true);
  const num = value => ({ type: "int", value });
  const text = value => ({ type: "string", value });
  const before = imageDecodeCalls;
  await cacheHost.graphics("create", [num(1), num(40), num(30)]);
  await cacheHost.graphics("drawSprite", [num(1), text("cached")]);
  const afterInitialDraw = imageDecodeCalls;
  for (const [command, args] of [["cbgClear", []], ["cbgClearButton", []], ["cbgRemoveRange", [num(0), num(1)]]]) {
    await cacheHost.graphics(command, args);
    await cacheHost.graphics("drawSprite", [num(1), text("cached")]);
  }
  assert.equal(imageDecodeCalls, afterInitialDraw, "background clearing must retain an unrelated cached static draw");
  await cacheHost.reloadResources();
  await cacheHost.graphics("drawSprite", [num(1), text("cached")]);
  assert.ok(imageDecodeCalls > afterInitialDraw, "resource reload must invalidate cached static draws");
  cacheHost.dispose();
  imageDecodeCalls = before;
}
const caseBitmapFiles = new Map([
  ["resources/Foo.png", pngWithDimensions(2, 2)],
  ["resources/foo.png", pngWithDimensions(4, 4)],
  ["resources/Only.png", pngWithDimensions(3, 3)],
  ["resources/İ.png", pngWithDimensions(2, 2)],
  ["resources/i\u0307.png", pngWithDimensions(4, 4)],
  ["resources/sprites.csv", new TextEncoder().encode("AliasA,Only.png\nAliasB,ONLY.PNG\nDottedA,İ.png\nDottedB,i\u0307.png\n")],
]);
const caseBitmapProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") {
      return [...caseBitmapFiles.keys()].map((entry) => ({ path: entry, directory: false }));
    }
    return [];
  },
  async readFile(path) {
    return caseBitmapFiles.get(path) ?? null;
  },
};
const previousCaseBitmapDecoder = globalThis.createImageBitmap;
let caseBitmapDecodes = 0;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async (source) => {
    if (source instanceof Blob) {
      caseBitmapDecodes += 1;
      const data = new Uint8Array(await source.arrayBuffer());
      const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
      return { width: view.getUint32(16), height: view.getUint32(20), close() {} };
    }
    return { width: source.width, height: source.height, close() {} };
  },
});
const caseBitmapHost = new ProjectHost(caseBitmapProvider, () => true);
const caseBitmapString = (value) => ({ type: "string", value });
const caseBitmapInt = (value) => ({ type: "int", value });
assert.equal(
  await caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(1), caseBitmapString("resources/Foo.png"), caseBitmapInt(1),
  ]),
  1,
);
assert.equal(await caseBitmapHost.graphics("getWidth", [caseBitmapInt(1)]), 2);
assert.equal(
  await caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(2), caseBitmapString("resources/foo.png"), caseBitmapInt(1),
  ]),
  1,
);
assert.equal(await caseBitmapHost.graphics("getWidth", [caseBitmapInt(2)]), 4);
await assert.rejects(
  caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(7), caseBitmapString("resources/FOO.PNG"), caseBitmapInt(1),
  ]),
  /ambiguous/i,
);
await caseBitmapHost.writeFile("resources/foo.png", pngWithDimensions(5, 5));
assert.equal(
  await caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(3), caseBitmapString("resources/foo.png"), caseBitmapInt(1),
  ]),
  1,
);
assert.equal(await caseBitmapHost.graphics("getWidth", [caseBitmapInt(3)]), 5);
assert.equal(
  await caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(4), caseBitmapString("resources/Foo.png"), caseBitmapInt(1),
  ]),
  1,
);
assert.equal(await caseBitmapHost.graphics("getWidth", [caseBitmapInt(4)]), 5);
const beforeAliasDecode = caseBitmapDecodes;
for (const [id, path] of [[5, "resources/Only.png"], [6, "resources/ONLY.PNG"]]) {
  assert.equal(await caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(id), caseBitmapString(path), caseBitmapInt(1),
  ]), 1);
  assert.equal(await caseBitmapHost.graphics("getWidth", [caseBitmapInt(id)]), 3);
}
assert.equal(caseBitmapDecodes - beforeAliasDecode, 1, "aliases of one physical file must share a bitmap");
for (const [name, z] of [["AliasA", 1], ["AliasB", 2]]) {
  assert.equal(await caseBitmapHost.graphics("cbgSetSprite", [
    caseBitmapString(name), caseBitmapInt(0), caseBitmapInt(0), caseBitmapInt(z),
  ]), 1);
}
const aliasBackgroundContext = new OffscreenCanvas(10, 10).getContext("2d");
const beforeBackgroundDecode = caseBitmapDecodes;
await caseBitmapHost.renderClientBackground(aliasBackgroundContext, aliasBackgroundContext, 10, 10, -1);
assert.equal(caseBitmapDecodes - beforeBackgroundDecode, 1, "background aliases must share a bitmap");
await caseBitmapHost.graphics("cbgRemoveRange", [caseBitmapInt(1), caseBitmapInt(1)]);
await caseBitmapHost.renderClientBackground(aliasBackgroundContext, aliasBackgroundContext, 10, 10, -1);
assert.equal(caseBitmapDecodes - beforeBackgroundDecode, 1, "retained background aliases must keep their canonical bitmap");
for (const [id, path, width] of [[8, "resources/İ.png", 2], [9, "resources/i\u0307.png", 4]]) {
  assert.equal(await caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(id), caseBitmapString(path), caseBitmapInt(1),
  ]), 1);
  assert.equal(await caseBitmapHost.graphics("getWidth", [caseBitmapInt(id)]), width);
}
assert.equal(await caseBitmapHost.spriteCreated("DottedA"), true);
assert.equal(await caseBitmapHost.spriteCreated("DottedB"), true);
await caseBitmapHost.writeFile("resources/İ.png", pngWithDimensions(5, 5));
for (const [id, path, width] of [[10, "resources/İ.png", 5], [11, "resources/i\u0307.png", 4]]) {
  assert.equal(await caseBitmapHost.graphics("createFromFile", [
    caseBitmapInt(id), caseBitmapString(path), caseBitmapInt(1),
  ]), 1);
  assert.equal(await caseBitmapHost.graphics("getWidth", [caseBitmapInt(id)]), width);
}
caseBitmapHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: previousCaseBitmapDecoder,
});
writes.set("resources/sprites.csv", new TextEncoder().encode("Oversized,face.png\n"));
writes.set("resources/face.png", pngWithDimensions(8193, 1));
const oversizedPngHost = new ProjectHost(provider, () => true);
assert.equal(await oversizedPngHost.spriteCreated("oversized"), false);
assert.equal(imageDecodeCalls, 0);
oversizedPngHost.dispose();
writes.set("resources/face.png", webpWithDimensions(8193, 1));
const oversizedWebpHost = new ProjectHost(provider, () => true);
assert.equal(await oversizedWebpHost.spriteCreated("oversized"), false);
assert.equal(imageDecodeCalls, 0);
oversizedWebpHost.dispose();
writes.set("resources/sprites.csv", new TextEncoder().encode("Svg,face.svg\n"));
writes.set(
  "resources/face.svg",
  new TextEncoder().encode('<svg viewBox="0 0 1 1" width="100%" height="100%"></svg>'),
);
const unboundedSvgHost = new ProjectHost(provider, () => true);
assert.equal(await unboundedSvgHost.spriteCreated("svg"), false);
assert.equal(imageDecodeCalls, 0);
unboundedSvgHost.dispose();
writes.set(
  "resources/face.svg",
  new TextEncoder().encode('<svg width="1" height="1"><animate attributeName="width" from="100000" to="100000" dur="10s"/></svg>'),
);
const animatedSvgHost = new ProjectHost(provider, () => true);
assert.equal(await animatedSvgHost.spriteImage("svg"), null);
assert.equal(imageDecodeCalls, 0);
animatedSvgHost.dispose();
writes.set("resources/sprites.csv", new TextEncoder().encode("Large,face.png,0,0,1,1\n"));
writes.set("resources/face.png", pngWithDimensions(4096, 4096));
const largeImageHost = new ProjectHost(provider, () => true);
assert.equal(await largeImageHost.spriteCreated("large"), true);
assert.ok(await largeImageHost.spriteImage("large"));
// Creation validates the encoded resource, then image materialization decodes it again.
assert.equal(imageDecodeCalls, 2);
largeImageHost.dispose();

const resourceLimitEntries = (count) => [
  { path: "resources/sprites.csv", directory: false },
  ...Array.from({ length: count - 1 }, (_value, index) => ({
    path: `resources/asset-${index}.png`,
    directory: false,
  })),
];
assert.equal(MAX_RESOURCE_FILES, 4096);
const resourceLimitProvider = {
  ...provider,
  async list(path) {
    if (path === "resources") return resourceLimitEntries(2_080);
    return provider.list(path);
  },
  async readFile(path) {
    if (path === "resources/sprites.csv") return new TextEncoder().encode("Large,asset-0.png\n");
    if (path.startsWith("resources/asset-")) return pngWithDimensions(1, 1);
    return provider.readFile(path);
  },
};
const largeResourceHost = new ProjectHost(resourceLimitProvider, () => true);
assert.equal(await largeResourceHost.spriteCreated("large"), true);
largeResourceHost.dispose();
const excessiveResourceHost = new ProjectHost({
  ...resourceLimitProvider,
  async list(path) {
    if (path === "resources") return resourceLimitEntries(MAX_RESOURCE_FILES + 1);
    return resourceLimitProvider.list(path);
  },
}, () => true);
await assert.rejects(
  excessiveResourceHost.spriteCreated("large"),
  /resource inventory exceeds 4096 files/,
);
excessiveResourceHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: imageDecoder,
});
const graphicsBudgetHost = new ProjectHost(provider, () => true);
const graphicsInt = (value) => ({ type: "int", value });
const graphicsString = (value) => ({ type: "string", value });
await assert.rejects(
  graphicsBudgetHost.graphics("create", [graphicsInt(1), graphicsInt(4097), graphicsInt(1)]),
  /GCREATE dimensions out of range/,
);
assert.equal(
  await graphicsBudgetHost.graphics("create", [graphicsInt(1), graphicsInt(1), graphicsInt(1)]),
  1,
);
await assert.rejects(
  graphicsBudgetHost.graphics("spriteCreate", [
    graphicsString("oversized-crop"),
    graphicsInt(1),
    graphicsInt(0),
    graphicsInt(0),
    graphicsInt(2147483647),
    graphicsInt(1),
  ]),
  /SPRITECREATE dimensions out of range/,
);
const emptyAnimationHost = new ProjectHost(provider, () => true);
assert.equal(
  await emptyAnimationHost.graphics("spriteAnimeCreate", [
    graphicsString("empty-animation"),
    graphicsInt(1),
    graphicsInt(1),
  ]),
  1,
);
assert.equal(
  await emptyAnimationHost.graphics("cbgSetSprite", [
    graphicsString("empty-animation"),
    graphicsInt(0),
    graphicsInt(0),
    graphicsInt(1),
  ]),
  1,
);
const emptyAnimationContext = new OffscreenCanvas(1, 1).getContext("2d");
assert.equal(
  await emptyAnimationHost.renderClientBackground(
    emptyAnimationContext,
    emptyAnimationContext,
    1,
    1,
    -1,
  ),
  null,
);
emptyAnimationHost.dispose();
const graphicsPixelsHost = new ProjectHost(provider, () => true);
for (const id of [1, 2]) {
  assert.equal(
    await graphicsPixelsHost.graphics("create", [
      graphicsInt(id),
      graphicsInt(4096),
      graphicsInt(4096),
    ]),
    1,
  );
}
await assert.rejects(
  graphicsPixelsHost.graphics("create", [
    graphicsInt(3),
    graphicsInt(4096),
    graphicsInt(4096),
  ]),
  /graphics memory budget/,
);
graphicsPixelsHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 4096, height: 4096, close() {} }),
});
writes.set("resources/face.png", pngWithDimensions(4096, 4096));
const graphicsCacheBudgetHost = new ProjectHost(provider, () => true);
assert.equal(
  await graphicsCacheBudgetHost.graphics("createFromFile", [
    graphicsInt(1),
    graphicsString("face.png"),
  ]),
  1,
);
assert.equal(
  await graphicsCacheBudgetHost.graphics("createFromFile", [
    graphicsInt(2),
    graphicsString("face.png"),
  ]),
  1,
);
graphicsCacheBudgetHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: imageDecoder,
});
const graphicsDisposeFiles = new Map();
const graphicsDisposeProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") {
      return [...graphicsDisposeFiles.keys()].map((entry) => ({
        path: entry,
        directory: false,
      }));
    }
    return [];
  },
  async readFile(path) {
    return graphicsDisposeFiles.get(path) ?? null;
  },
};
const graphicsDisposeCacheHost = new ProjectHost(graphicsDisposeProvider, () => true);
const graphicsDisposeLoads = [];
for (let cycle = 0; cycle < 2; cycle += 1) {
  for (let index = 0; index < 16; index += 1) {
    const id = cycle * 16 + index;
    graphicsDisposeFiles.set(`resources/cache-${id}.png`, pngWithDimensions(1, 1));
    graphicsDisposeLoads.push(
      await graphicsDisposeCacheHost.graphics("createFromFile", [
        graphicsInt(id), graphicsString(`cache-${id}.png`),
      ]),
    );
    assert.equal(
      await graphicsDisposeCacheHost.graphics("dispose", [graphicsInt(id)]),
      1,
    );
  }
}
graphicsDisposeFiles.set("resources/cache-fresh.png", pngWithDimensions(1, 1));
assert.equal(graphicsDisposeLoads.filter(Boolean).length, 32);
assert.equal(
  await graphicsDisposeCacheHost.graphics("createFromFile", [
    graphicsInt(100), graphicsString("cache-fresh.png"),
  ]),
  1,
);
graphicsDisposeCacheHost.dispose();
for (let id = 2; id <= 32; id += 1) {
  assert.equal(
    await graphicsBudgetHost.graphics("create", [graphicsInt(id), graphicsInt(1), graphicsInt(1)]),
    1,
  );
}
await assert.rejects(
  graphicsBudgetHost.graphics("create", [graphicsInt(33), graphicsInt(1), graphicsInt(1)]),
  /graphics memory budget/,
);
graphicsBudgetHost.dispose();
writes.set(
  "resources/sprites.csv",
  new TextEncoder().encode(
    "Oversized,face.png,0,0,1,1,0,0,1000,4097,1\nAnim,ANIME,1,1\nAnim,face.png,0,0,1,1,0,0,2147483648\n",
  ),
);
writes.set("resources/face.png", pngWithDimensions(1, 1));
const boundedSpriteHost = new ProjectHost(provider, () => true);
assert.equal(await boundedSpriteHost.spriteCreated("oversized"), false);
assert.equal((await boundedSpriteHost.spriteImage("anim"))?.frames?.[0]?.delay, 1);
boundedSpriteHost.dispose();
writes.set(
  "resources/sprites.csv",
  new TextEncoder().encode(
    "Crop,face.png,0,0,8192,8192,0,0,1000,1,1\n",
  ),
);
writes.set("resources/face.png", pngWithDimensions(8192, 8192));
const oversizedCropHost = new ProjectHost(provider, () => true);
assert.equal(await oversizedCropHost.spriteCreated("crop"), false);
oversizedCropHost.dispose();
writes.set("resources/sprites.csv", new TextEncoder().encode("Large,face.png,4100,0,10,1\nFull,face.png\n"));
writes.set("resources/face.png", pngWithDimensions(4140, 1));
const largeSourceDecoder = globalThis.createImageBitmap;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 4140, height: 1, close() {} }),
});
const largeSourceSpriteHost = new ProjectHost(provider, () => true);
assert.equal(await largeSourceSpriteHost.spriteCreated("large"), true);
assert.equal(await largeSourceSpriteHost.spriteState("large", "width"), 10);
assert.equal(await largeSourceSpriteHost.spriteCreated("full"), false);
largeSourceSpriteHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: largeSourceDecoder,
});
writes.set("resources/sprites.csv", new TextEncoder().encode([
  "Partial,face.png,18,18,4,4,-3,5,100,8,8",
  "Negative,face.png,-2,-2,4,4",
  "TouchLeft,face.png,-4,0,4,4",
  "TouchRight,face.png,20,0,4,4",
  "TouchTop,face.png,0,-4,4,4",
  "TouchBottom,face.png,0,20,4,4",
  "Huge,face.png,-2,0,4097,4",
  "Zero,face.png,0,0,0,4",
].join("\n")));
writes.set("resources/face.png", pngWithDimensions(20, 20));
const partialSpriteDecoder = globalThis.createImageBitmap;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 20, height: 20, close() {} }),
});
const partialSpriteHost = new ProjectHost(provider, () => true);
for (const name of ["Partial", "Negative"]) assert.equal(await partialSpriteHost.spriteCreated(name), true);
for (const name of ["TouchLeft", "TouchRight", "TouchTop", "TouchBottom", "Huge", "Zero"]) {
  assert.equal(await partialSpriteHost.spriteCreated(name), false, name);
}
assert.equal(await partialSpriteHost.spriteState("Partial", "width"), 8);
assert.equal(await partialSpriteHost.spriteState("Partial", "x"), -3);
assert.equal(await partialSpriteHost.spriteState("Partial", "y"), 5);
partialSpriteHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: partialSpriteDecoder,
});
writes.set(
  "resources/sprites.csv",
  new TextEncoder().encode("A,face.png\nB,face.png\nC,face.png\n"),
);
writes.set("resources/face.png", pngWithDimensions(4096, 4096));
const generatedSpriteDecoder = globalThis.createImageBitmap;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 4096, height: 4096, close() {} }),
});
const generatedSpriteBudgetHost = new ProjectHost(provider, () => true);
assert.ok(await generatedSpriteBudgetHost.spriteImage("a"));
assert.ok(await generatedSpriteBudgetHost.spriteImage("b"));
assert.equal(await generatedSpriteBudgetHost.spriteImage("c"), null);
generatedSpriteBudgetHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: generatedSpriteDecoder,
});
const generatedDynamicSpriteBudgetHost = new ProjectHost(provider, () => true);
assert.equal(
  await generatedDynamicSpriteBudgetHost.graphics("create", [
    graphicsInt(1),
    graphicsInt(4096),
    graphicsInt(4096),
  ]),
  1,
);
for (const name of ["D1", "D2", "D3"]) {
  assert.equal(
    await generatedDynamicSpriteBudgetHost.graphics("spriteCreate", [
      graphicsString(name),
      graphicsInt(1),
    ]),
    1,
  );
}
assert.ok(await generatedDynamicSpriteBudgetHost.spriteImage("d1"));
assert.ok(await generatedDynamicSpriteBudgetHost.spriteImage("d2"));
assert.equal(await generatedDynamicSpriteBudgetHost.spriteImage("d3"), null);
assert.equal(
  await generatedDynamicSpriteBudgetHost.graphics("spriteAnimeCreate", [
    graphicsString("ANIM"),
    graphicsInt(4096),
    graphicsInt(4096),
  ]),
  1,
);
assert.equal(
  await generatedDynamicSpriteBudgetHost.graphics("spriteAnimeAddFrame", [
    graphicsString("ANIM"),
    graphicsInt(1),
    graphicsInt(0),
    graphicsInt(0),
    graphicsInt(4096),
    graphicsInt(4096),
    graphicsInt(0),
    graphicsInt(0),
    graphicsInt(1),
  ]),
  1,
);
assert.equal(await generatedDynamicSpriteBudgetHost.spriteImage("anim"), null);
assert.equal(
  await generatedDynamicSpriteBudgetHost.graphics("spriteDispose", [
    graphicsString("D1"),
  ]),
  1,
);
assert.ok(await generatedDynamicSpriteBudgetHost.spriteImage("anim"));
await generatedDynamicSpriteBudgetHost.graphics("spriteDispose", [graphicsString("ANIM")]);
assert.equal(
  await generatedDynamicSpriteBudgetHost.graphics("create", [
    graphicsInt(2),
    graphicsInt(2048),
    graphicsInt(2048),
  ]),
  1,
);
assert.equal(
  await generatedDynamicSpriteBudgetHost.graphics("spriteCreate", [
    graphicsString("SMALL"),
    graphicsInt(2),
  ]),
  1,
);
assert.ok(await generatedDynamicSpriteBudgetHost.spriteImage("small"));
const originalGeneratedCreateObjectUrl = URL.createObjectURL;
const originalGeneratedRevokeObjectUrl = URL.revokeObjectURL;
const generatedRevokeUrls = [];
URL.createObjectURL = (blob) => originalGeneratedCreateObjectUrl(blob);
URL.revokeObjectURL = (url) => {
  generatedRevokeUrls.push(url);
  originalGeneratedRevokeObjectUrl(url);
};
try {
  assert.equal(
    await generatedDynamicSpriteBudgetHost.graphics("spriteAnimeCreate", [
      graphicsString("PARTIAL"),
      graphicsInt(4096),
      graphicsInt(4096),
    ]),
    1,
  );
  for (const frame of [
    [graphicsInt(1), graphicsInt(0), graphicsInt(0), graphicsInt(1), graphicsInt(1)],
    [graphicsInt(1), graphicsInt(0), graphicsInt(0), graphicsInt(4096), graphicsInt(4096)],
  ]) {
    assert.equal(
      await generatedDynamicSpriteBudgetHost.graphics("spriteAnimeAddFrame", [
        graphicsString("PARTIAL"),
        ...frame,
        graphicsInt(0),
        graphicsInt(0),
        graphicsInt(1),
      ]),
      1,
    );
  }
  assert.equal(await generatedDynamicSpriteBudgetHost.spriteImage("partial"), null);
  assert.ok(generatedRevokeUrls.length >= 1, "partial animation URLs must be released");
  await generatedDynamicSpriteBudgetHost.graphics("spriteDispose", [graphicsString("D2")]);
  await generatedDynamicSpriteBudgetHost.graphics("spriteDispose", [graphicsString("SMALL")]);
  assert.ok(await generatedDynamicSpriteBudgetHost.spriteImage("partial"));
} finally {
  URL.createObjectURL = originalGeneratedCreateObjectUrl;
  URL.revokeObjectURL = originalGeneratedRevokeObjectUrl;
}
generatedDynamicSpriteBudgetHost.dispose();
writes.set("resources/sprites.csv", new TextEncoder().encode(spriteSource));
writes.set("resources/face.png", new Uint8Array([1, 2, 3]));
assert.equal(await host.spriteCreated("face"), true);
assert.equal(await host.spriteCreated("FACE"), true);
assert.equal(await host.spriteCreated(" face "), false);
assert.equal(
  await host.graphics("spriteSetPosition", [
    { type: "string", value: "face" },
    { type: "int", value: 10 },
    { type: "int", value: 20 },
  ]),
  1,
);
assert.equal(await host.spriteState("face", "x"), 10);
assert.equal(await host.spriteState("face", "y"), 20);
await host.reloadResources();
assert.equal(await host.spriteState("face", "x"), 10);
assert.equal(await host.spriteState("face", "y"), 20);
writes.set(
  "resources/sprites.csv",
  new TextEncoder().encode("Face,face.png,1,2,8,9\n"),
);
await host.reloadResources();
assert.equal(await host.spriteState("face", "width"), 8);
assert.equal(await host.spriteState("face", "height"), 9);
assert.equal(await host.spriteState("face", "x"), 10);
assert.equal(await host.spriteState("face", "y"), 20);
assert.equal(await host.graphics("create", [
  { type: "int", value: 998877 },
  { type: "int", value: 1 },
  { type: "int", value: 1 },
]), 1);
assert.equal(await host.graphics("spriteCreate", [
  { type: "string", value: "resource-state" },
  { type: "int", value: 998877 },
]), 1);
writes.set("resources/sprites.csv", new TextEncoder().encode("Updated,face.png,0,0,1,1\n"));
assert.equal(await host.spriteCreated("face"), true);
await host.reloadResources();
assert.equal(await host.spriteCreated("face"), false);
assert.equal(await host.spriteCreated("updated"), true);
assert.equal(await host.spriteCreated("resource-state"), true);
assert.equal(await host.graphics("spriteDispose", [
  { type: "string", value: "resource-state" },
]), 1);
writes.set("resources/sprites.csv", new TextEncoder().encode(spriteSource));
await host.reloadResources();
assert.equal(await host.spriteCreated("face"), true);
assert.equal(await host.spriteCreated("walk"), true);
assert.equal(await host.spriteCreated("walk"), true);
assert.equal(await host.spriteCreated("broken"), false);
assert.equal(await host.spriteCreated("outside"), false);
assert.equal(await host.spriteState("face", "width"), 10);
assert.equal(await host.spriteState("face", "height"), 20);
assert.equal(await host.spriteState("face", "x"), -3);
assert.equal(await host.spriteState("face", "y"), 4);
assert.equal(await host.spriteState("sized", "width"), 40);
assert.equal(await host.spriteState("sized", "height"), 30);
assert.equal(await host.spriteState("sized", "x"), -3);
assert.equal(await host.spriteState("sized", "y"), 4);
assert.equal(await host.spriteState("walk", "width"), 32);
assert.equal(await host.spriteState("walk", "height"), 48);
assert.equal(await host.spriteState("missing", "width"), 0);
assert.ok(closedBitmaps >= 1);
const spriteImage = await host.spriteImage("face");
assert.deepEqual(
  spriteImage && {
    width: spriteImage.width,
    height: spriteImage.height,
    x: spriteImage.x,
    y: spriteImage.y,
  },
  { width: 10, height: 20, x: -3, y: 4 },
);
assert.deepEqual(drawnRegion, [1, 2, 10, 20, 0, 0, 10, 20]);
const previousSpriteUrl = spriteImage?.url;
assert.equal(
  await host.graphics("spriteSetPosition", [
    { type: "string", value: "face" },
    { type: "int", value: 10 },
    { type: "int", value: 20 },
  ]),
  1,
);
writes.set("resources/sprites.csv", new TextEncoder().encode("Updated,face.png,0,0,1,1\n"));
const failedResourceReload = await host.prepareResourceReload();
assert.equal(await host.spriteCreated("face"), false);
assert.equal(await host.spriteCreated("updated"), true);
failedResourceReload.rollback();
assert.equal(await host.spriteState("face", "x"), 10);
assert.equal(await host.spriteState("face", "y"), 20);

const cancelledReloadFiles = new Map([
  ["resources/sprites.csv", new TextEncoder().encode("Face,face.png\n")],
  ["resources/face.png", new Uint8Array([1, 2, 3])],
]);
let cancelledReloadSignal;
let blockCancelledReloadRead = false;
let failSpriteRead = false;
const cancelledReloadProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") {
      return [...cancelledReloadFiles.keys()].map((entryPath) => ({
        path: entryPath,
        directory: false,
      }));
    }
    return [];
  },
  async readFile(path, signal) {
    if (failSpriteRead && path === "resources/sprites.csv") {
      failSpriteRead = false;
      throw new Error("HTTP 503");
    }
    if (blockCancelledReloadRead && path === "resources/sprites.csv") {
      cancelledReloadSignal = signal;
      await new Promise((resolve) => {
        signal?.addEventListener("abort", resolve, { once: true });
      });
    }
    return cancelledReloadFiles.get(path)?.slice() ?? null;
  },
};
const cancelledReloadHost = new ProjectHost(cancelledReloadProvider, () => false);
assert.equal(await cancelledReloadHost.spriteCreated("face"), true);
blockCancelledReloadRead = true;
const cancelledReload = new AbortController();
const cancelledReloadReason = new Error("resource reload cancelled");
const cancelledReloadPromise = cancelledReloadHost.prepareResourceReload(
  cancelledReload.signal,
);
while (!cancelledReloadSignal) await new Promise((resolve) => setTimeout(resolve, 0));
cancelledReload.abort(cancelledReloadReason);
await assert.rejects(
  cancelledReloadPromise,
  (error) => error === cancelledReloadReason,
);
assert.equal(await cancelledReloadHost.spriteCreated("face"), true);
assert.equal(await cancelledReloadHost.spriteCreated("updated"), false);
blockCancelledReloadRead = false;
const admittedResources = await providerResourceInventory(cancelledReloadProvider);
const originalSpriteFile = cancelledReloadFiles.get("resources/sprites.csv");
for (const stageContents of [new TextEncoder().encode("Updated,face.png\n"), null]) {
  if (stageContents) cancelledReloadFiles.set("resources/sprites.csv", stageContents);
  else cancelledReloadFiles.delete("resources/sprites.csv");
  const staged = await cancelledReloadHost.prepareResourceReload(undefined, admittedResources);
  assert.equal(staged.commit(), false, "staging must match the admitted resource bytes and listings");
  cancelledReloadFiles.set("resources/sprites.csv", originalSpriteFile);
  assert.equal(await cancelledReloadHost.spriteCreated("face"), true);
  assert.equal(await cancelledReloadHost.spriteCreated("updated"), false);
}
failSpriteRead = true;
const incompleteReload = await cancelledReloadHost.prepareResourceReload(undefined, admittedResources);
assert.equal(incompleteReload.commit(), false);
assert.equal(await cancelledReloadHost.spriteCreated("face"), true);
const verifiedReload = await cancelledReloadHost.prepareResourceReload(undefined, admittedResources);
assert.equal(verifiedReload.commit(), true);
cancelledReloadHost.dispose();

const postPrepareReloadController = new AbortController();
const postPrepareReload = await host.prepareResourceReload(
  postPrepareReloadController.signal,
);
postPrepareReloadController.abort(new Error("resource reload committed too late"));
assert.equal(postPrepareReload.current(), false);
assert.equal(postPrepareReload.commit(), false);
assert.equal(await host.spriteCreated("face"), true);

assert.equal(
  await host.graphics("spriteSetPosition", [
    { type: "string", value: "face" },
    { type: "int", value: -3 },
    { type: "int", value: 4 },
  ]),
  1,
);
writes.set("resources/sprites.csv", new TextEncoder().encode(spriteSource));
assert.equal(await host.spriteCreated("face"), true);
assert.equal(await host.spriteCreated("updated"), false);
assert.equal((await host.spriteImage("face"))?.url, previousSpriteUrl);
const sizedImage = await host.spriteImage("sized");
assert.deepEqual(
  sizedImage && {
    width: sizedImage.width,
    height: sizedImage.height,
    x: sizedImage.x,
    y: sizedImage.y,
  },
  { width: 40, height: 30, x: -3, y: 4 },
);
const backgroundDecode = globalThis.createImageBitmap;
let backgroundDecodeCalls = 0;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async (...args) => {
    backgroundDecodeCalls += 1;
    return backgroundDecode(...args);
  },
});
const backgroundImage = await host.backgroundImage("FACE");
assert.equal(backgroundDecodeCalls, 0);
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: backgroundDecode,
});
assert.deepEqual(
  backgroundImage && {
    name: backgroundImage.name,
    baseWidth: backgroundImage.baseWidth,
    baseHeight: backgroundImage.baseHeight,
    x: backgroundImage.x,
    y: backgroundImage.y,
    width: backgroundImage.width,
    height: backgroundImage.height,
  },
  {
    name: "Face",
    baseWidth: 40,
    baseHeight: 30,
    x: -12,
    y: 6,
    width: 40,
    height: 30,
  },
);
const sizedBackground = await host.backgroundImage("sized");
assert.deepEqual(
  sizedBackground && {
    name: sizedBackground.name,
    baseWidth: sizedBackground.baseWidth,
    baseHeight: sizedBackground.baseHeight,
    x: sizedBackground.x,
    y: sizedBackground.y,
    width: sizedBackground.width,
    height: sizedBackground.height,
  },
  {
    name: "Sized",
    baseWidth: 40,
    baseHeight: 30,
    x: -3,
    y: 4,
    width: 20,
    height: 10,
  },
);
assert.equal(await host.backgroundImage("walk"), null);
assert.equal(await host.backgroundImage("missing"), null);
const animatedImage = await host.spriteImage("walk");
assert.deepEqual(
  animatedImage && {
    width: animatedImage.width,
    height: animatedImage.height,
    frames: animatedImage.frames?.map(({ width, height, x, y, delay }) => ({
      width,
      height,
      x,
      y,
      delay,
    })),
  },
  {
    width: 32,
    height: 48,
    frames: [{ width: 10, height: 20, x: 3, y: 4, delay: 160 }],
  },
);
assert.ok(closedBitmaps >= 6);

const int = (value) => ({ type: "int", value });
const str = (value) => ({ type: "string", value });
const cbgContext = new OffscreenCanvas(100, 100).getContext("2d");
assert.equal(
  await host.graphics("cbgSetSprite", [str("face"), int(0), int(0), int(1)]),
  1,
);
drawnRegion = null;
await host.renderClientBackground(cbgContext, cbgContext, 100, 100, -1);
assert.deepEqual(drawnRegion?.slice(0, 4), [1, 2, 10, 20]);
writes.set(
  "resources/sprites.csv",
  new TextEncoder().encode("Face,face.png,5,6,7,8,0,0\n"),
);
await host.reloadResources();
drawnRegion = null;
await host.renderClientBackground(cbgContext, cbgContext, 100, 100, -1);
assert.deepEqual(drawnRegion?.slice(0, 4), [5, 6, 7, 8]);
await host.graphics("cbgClear", []);
writes.set("resources/sprites.csv", new TextEncoder().encode(spriteSource));
await host.reloadResources();
assert.equal(
  await host.graphics("createFromFile", [int(5), str("face.png")]),
  1,
);
assert.equal(await host.graphics("getWidth", [int(5)]), 40);
assert.equal(await host.graphics("getHeight", [int(5)]), 30);
assert.equal(
  await host.graphics("createFromFile", [int(5), str("face.png")]),
  0,
);
assert.equal(
  await host.graphics("createFromFile", [
    int(6),
    str("resources/face.png"),
    int(1),
  ]),
  1,
);
assert.equal(
  await host.graphics("createFromFile", [int(8), str("missing.png")]),
  0,
);
await assert.rejects(
  host.graphics("createFromFile", [int(9), str("/tmp/face.png")]),
  /cannot access native absolute paths/,
);
assert.equal(await host.graphics("create", [int(7), int(20), int(10)]), 1);
const cancelledGraphics = new AbortController();
cancelledGraphics.abort();
await assert.rejects(
  host.graphics(
    "save",
    [int(7), int(1), str("img0001.png")],
    cancelledGraphics.signal,
  ),
  { name: "AbortError" },
);
assert.equal(await host.readFile("img0001.png"), null);
assert.equal(
  await host.graphics("save", [int(7), int(1), str("img0001.png")]),
  1,
);
assert.deepEqual([...(await host.readFile("img0001.png"))], [1]);
assert.equal(
  await host.graphics("load", [int(13), int(1), str("img0001.png")]),
  1,
);
assert.equal(await host.graphics("getWidth", [int(13)]), 40);
assert.equal(await host.graphics("getHeight", [int(13)]), 30);
assert.equal(
  await host.graphics("load", [int(13), int(1), str("img0001.png")]),
  0,
);
assert.equal(
  await host.graphics("load", [int(14), int(-1), str("img-001.png")]),
  0,
);
assert.equal(
  await host.graphics("save", [int(7), int(-1), str("img-001.png")]),
  0,
);
assert.equal(
  await host.graphics("save", [int(99), int(1), str("img0001.png")]),
  0,
);
assert.equal(
  await host.graphics("drawGraphics", [
    int(7),
    int(5),
    int(1),
    int(2),
    int(3),
    int(4),
    int(5),
    int(6),
    int(7),
    int(8),
  ]),
  1,
);
assert.deepEqual(drawnRegion, [5, 6, 7, 8, 1, 2, 3, 4]);
const colorMatrix = Array(25).fill(0);
for (const index of [0, 6, 12, 18, 24]) colorMatrix[index] = 256;
colorMatrix[20] = 26;
imageDataQueue = [{ data: new Uint8ClampedArray([100, 150, 200, 250]) }];
assert.equal(
  await host.graphics("drawGraphics", [
    int(7),
    int(5),
    int(1),
    int(2),
    int(3),
    int(4),
    int(5),
    int(6),
    int(1),
    int(1),
    ...colorMatrix.map(int),
  ]),
  1,
);
assert.deepEqual(putPixels, { data: [126, 150, 200, 250], x: 0, y: 0 });
assert.deepEqual(drawnRegion, [0, 0, 1, 1, 1, 2, 3, 4]);
assert.equal(
  await host.graphics("drawSprite", [
    int(7),
    str("face"),
    int(10),
    int(20),
    int(100),
    int(200),
  ]),
  1,
);
assert.deepEqual(drawnRegion, [1, 2, 10, 20, -20, 60, 100, 200]);
assert.equal(
  await host.graphics("drawSprite", [
    int(7),
    str("sized"),
    int(10),
    int(20),
    int(80),
    int(60),
  ]),
  1,
);
assert.deepEqual(drawnRegion, [1, 2, 20, 10, 4, 28, 40, 20]);
assert.equal(
  await host.graphics("drawSprite", [
    int(7),
    str("sizedorigin"),
    int(10),
    int(20),
    int(80),
    int(60),
  ]),
  1,
);
assert.deepEqual(drawnRegion, [1, 2, 20, 10, 10, 20, 80, 60]);
assert.equal(
  await host.graphics("spriteGetColor", [str("sized"), int(20), int(15)]),
  0x78123456,
);
// SPRITEGETCOLOR uses the source origin even when the sprite has a destination size.
assert.deepEqual(drawnRegion, [21, 17, 1, 1, 0, 0, 1, 1]);
assert.deepEqual(sampledPixel, [0, 0]);
assert.equal(
  await host.graphics("spriteGetColor", [str("face"), int(5), int(10)]),
  0x78123456,
);
assert.deepEqual(drawnRegion, [6, 12, 1, 1, 0, 0, 1, 1]);
assert.deepEqual(sampledPixel, [0, 0]);
imageDataQueue = [{ data: new Uint8ClampedArray([100, 150, 200, 250]) }];
assert.equal(
  await host.graphics("drawSprite", [
    int(7),
    str("face"),
    int(10),
    int(20),
    int(100),
    int(200),
    ...colorMatrix.map(int),
  ]),
  1,
);
assert.deepEqual(putPixels, { data: [126, 150, 200, 250], x: 0, y: 0 });
assert.deepEqual(drawnRegion, [-20, 60, 100, 200]);
assert.equal(await host.graphics("drawSprite", [int(7), str("walk")]), 1);
assert.deepEqual(drawnRegion, [1, 2, 10, 20, 3, 4, 10, 20]);
assert.equal(await host.graphics("drawSprite", [int(7), str("missing")]), 0);
assert.equal(
  await host.graphics("drawSprite", [
    int(7),
    str("walk"),
    int(0),
    int(0),
    int(0),
    int(20),
  ]),
  0,
);
assert.equal(
  await host.graphics("drawGraphics", [
    int(7),
    int(99),
    int(0),
    int(0),
    int(1),
    int(1),
    int(0),
    int(0),
    int(1),
    int(1),
  ]),
  0,
);
await assert.rejects(
  host.graphics("drawGraphics", [
    int(7),
    int(5),
    int(0),
    int(0),
    int(0),
    int(1),
    int(0),
    int(0),
    int(1),
    int(1),
  ]),
  /rectangle cannot be empty/,
);
assert.equal(await host.graphics("create", [int(10), int(1), int(1)]), 1);
assert.equal(await host.graphics("create", [int(11), int(1), int(1)]), 1);
assert.equal(await host.graphics("create", [int(12), int(1), int(1)]), 1);
imageDataQueue = [
  { data: new Uint8ClampedArray([100, 150, 200, 250]) },
  { data: new Uint8ClampedArray([0, 0, 127, 0]) },
  { data: new Uint8ClampedArray([20, 30, 40, 50]) },
];
assert.equal(
  await host.graphics("drawGraphicsMasked", [
    int(10),
    int(11),
    int(12),
    int(0),
    int(0),
  ]),
  1,
);
assert.deepEqual(putPixels, { data: [60, 90, 120, 150], x: 0, y: 0 });
assert.equal(
  await host.graphics("drawGraphicsMasked", [
    int(10),
    int(11),
    int(12),
    int(-1),
    int(0),
  ]),
  0,
);
transforms = [];
assert.equal(
  await host.graphics("drawGraphicsRotated", [int(7), int(5), int(90)]),
  1,
);
assert.deepEqual(transforms, [
  ["translate", 20, 15],
  ["rotate", Math.PI / 2],
  ["translate", -20, -15],
]);
assert.deepEqual(drawnRegion, [0, 0]);
transforms = [];
assert.equal(
  await host.graphics("drawGraphicsRotated", [
    int(7),
    int(5),
    int(-45),
    int(3),
    int(4),
  ]),
  1,
);
assert.deepEqual(transforms, [
  ["translate", 3, 4],
  ["rotate", -Math.PI / 4],
  ["translate", -3, -4],
]);
assert.equal(
  await host.graphics("drawGraphicsRotated", [int(7), int(99), int(90)]),
  0,
);
assert.equal(
  await host.graphics("drawGraphicsRotated", [int(99), int(5), int(90)]),
  0,
);
assert.equal(
  await host.graphics("setFont", [int(7), str("Brera Mono"), int(20), int(3)]),
  1,
);
assert.equal(
  await host.graphics("setFont", [int(7), str("Brera Mono"), int(20), int(19)]),
  1,
);
assert.equal(
  await host.graphics("setFont", [
    int(7),
    str("Brera Mono"),
    int(20),
    int((1n << 60n) | 11n),
  ]),
  1,
);
assert.equal(await host.graphics("getFont", [int(7)]), "Brera Mono");
assert.equal(await host.graphics("getFontSize", [int(7)]), 20);
assert.equal(await host.graphics("getFontStyle", [int(7)]), 11);
assert.deepEqual(
  await host.graphics("drawText", [
    int(7),
    str("text"),
    int(3),
    int(4),
    int(0xff010203),
    str("fallback"),
    int(0),
  ]),
  [1, 48, 20],
);
assert.deepEqual(drawnText, ["text", 3, 4]);
assert.deepEqual(outlinedText, ["text", 3, 4]);
assert.equal(canvasFont, 'italic 700 20px "Brera Mono"');
assert.deepEqual(
  await host.graphics("getTextSize", [
    str("text"),
    str("Brera Mono"),
    int(20),
    int(0),
  ]),
  [48, 20],
);
assert.deepEqual(
  await host.graphics("getTextSize", [
    str("text"),
    str("Brera Mono"),
    int(20),
    int(-1),
  ]),
  [48, 20],
);
assert.equal(await host.graphics("getWidth", [int(7)]), 20);
assert.equal(await host.graphics("getHeight", [int(7)]), 10);
assert.equal(await host.graphics("getWidth", [int(99)]), 0);
await assert.rejects(host.graphics("getBrush", [int(7)]), /requires GSETBRUSH/);
await assert.rejects(host.graphics("getPen", [int(7)]), /requires GSETPEN/);
assert.equal(
  await host.graphics("fillRectangle", [
    int(7),
    int(1),
    int(2),
    int(3),
    int(4),
    int(0xff010203),
  ]),
  1,
);
assert.equal(fillStyle, "rgba(1, 2, 3, 1)");
assert.equal(
  await host.graphics("drawLine", [
    int(7),
    int(1),
    int(2),
    int(3),
    int(4),
    int(0xff040506),
  ]),
  1,
);
assert.equal(strokeStyle, "rgba(4, 5, 6, 1)");
assert.equal(lineWidth, 1);
assert.equal(await host.graphics("setBrush", [int(7), int(0xff123456)]), 1);
assert.equal(await host.graphics("getBrush", [int(7)]), 0xff123456);
assert.equal(
  await host.graphics("setPen", [int(7), int(0xff654321), int(5)]),
  1,
);
assert.equal(await host.graphics("getPen", [int(7)]), 0xff654321);
assert.equal(await host.graphics("getPenWidth", [int(7)]), 5);
assert.equal(await host.graphics("setDashStyle", [int(7), int(3), int(2)]), 1);
assert.equal(
  await host.graphics("drawLine", [
    int(7),
    int(1),
    int(2),
    int(3),
    int(4),
    int(0xff040506),
  ]),
  1,
);
assert.deepEqual(lineDash, [15, 5, 5, 5]);
assert.equal(lineCap, "round");
assert.equal(
  await host.graphics("setPen", [int(7), int(0xff654321), int(2)]),
  1,
);
assert.equal(
  await host.graphics("drawLine", [
    int(7),
    int(1),
    int(2),
    int(3),
    int(4),
    int(0xff040506),
  ]),
  1,
);
assert.deepEqual(lineDash, [6, 2, 2, 2]);
assert.equal(lineCap, "round");
assert.equal(await host.graphics("setDashStyle", [int(99), int(4), int(2)]), 0);
assert.equal(
  await host.graphics("setDashStyle", [int(7), int(1), int(3), int(0xff765432)]),
  1,
);
triangleCaps = 0;
assert.equal(
  await host.graphics("drawLine", [
    int(7),
    int(1),
    int(2),
    int(3),
    int(4),
    int(0xff040506),
  ]),
  1,
);
assert.deepEqual(lineDash, [6, 2]);
assert.equal(lineCap, "butt");
assert.equal(triangleCaps, 2);
await assert.rejects(
  host.graphics("setDashStyle", [int(7), int(1), int(1)]),
  /cap out of range/,
);
assert.equal(await host.graphics("setDashStyle", [int(7), int(1), int(2)]), 1);
assert.equal(
  await host.graphics("drawLine", [int(7), int(1), int(2), int(3), int(4), int(0)]),
  1,
);
assert.deepEqual(lineDash, [6, 2]);
assert.equal(lineCap, "round");
assert.equal(await host.graphics("setDashStyle", [int(7), int(0), int(2)]), 1);
assert.equal(
  await host.graphics("drawLine", [int(7), int(1), int(2), int(3), int(4), int(0)]),
  1,
);
assert.deepEqual(lineDash, []);
assert.equal(lineCap, "butt");
assert.equal(await host.graphics("create", [int(15), int(4), int(4)]), 1);
assert.equal(
  await host.graphics("setDashStyle", [int(15), int(0), int(0), int(0xff123456)]),
  1,
);
assert.equal(await host.graphics("getPen", [int(15)]), 0xff123456);
assert.equal(
  await host.graphics("drawLine", [int(15), int(0), int(0), int(1), int(1), int(0)]),
  1,
);
assert.equal(strokeStyle, "rgba(18, 52, 86, 1)");
await assert.rejects(
  host.graphics("setDashStyle", [int(7), int(1), int(4)]),
  /cap out of range/,
);
await assert.rejects(
  host.graphics("setDashStyle", [int(7), int(5), int(0)]),
  /style out of range/,
);
assert.equal(
  await host.graphics("setPen", [int(7), int(0xff654321), int(0)]),
  1,
);
await assert.rejects(
  host.graphics("setPen", [int(7), int(0xff654321), int(-1)]),
  /width out of range/,
);
await assert.rejects(
  host.graphics("created", [int(-1)]),
  /graphics ID out of range/,
);
await assert.rejects(
  host.graphics("setBrush", [int(7), int(0x1_0000_0000)]),
  /ARGB color out of range/,
);
imageDataQueue = [{ data: new Uint8ClampedArray([0x12, 0x34, 0x56, 0x78]) }];
assert.equal(
  await host.graphics("setColor", [int(7), int(0xffabcdef), int(19), int(9)]),
  1,
);
assert.deepEqual(putPixels, { data: [0xab, 0xcd, 0xef, 0xff], x: 19, y: 9 });
assert.equal(
  await host.graphics("setColor", [int(7), int(0), int(20), int(9)]),
  0,
);
assert.equal(await host.graphics("spriteCreate", [str("runtime"), int(7)]), 1);
assert.equal(await host.graphics("spriteCreate", [str("RUNTIME"), int(7)]), 0);
assert.equal(await host.spriteCreated("Runtime"), true);
assert.equal(await host.spriteState("runtime", "width"), 20);
assert.equal(await host.spriteState("runtime", "height"), 10);
assert.equal(
  await host.graphics("spriteSetPosition", [str("runtime"), int(4), int(5)]),
  1,
);
assert.equal(
  await host.graphics("spriteMove", [str("runtime"), int(-2), int(3)]),
  1,
);
assert.equal(await host.spriteState("runtime", "x"), 2);
assert.equal(await host.spriteState("runtime", "y"), 8);
assert.equal(await host.graphics("drawSprite", [int(7), str("runtime")]), 1);
assert.deepEqual(drawnRegion, [0, 0, 20, 10, 2, 8, 20, 10]);
const runtimeImage = await host.spriteImage("runtime");
assert.deepEqual(
  runtimeImage && {
    width: runtimeImage.width,
    height: runtimeImage.height,
    x: runtimeImage.x,
    y: runtimeImage.y,
  },
  { width: 20, height: 10, x: 2, y: 8 },
);
assert.equal(
  await host.graphics("spriteGetColor", [str("runtime"), int(1), int(2)]),
  0x78123456,
);
assert.equal(
  await host.graphics("spriteGetColor", [str("runtime"), int(20), int(2)]),
  -1,
);
assert.equal(
  await host.graphics("spriteCreate", [
    str("reverse"),
    int(7),
    int(12),
    int(8),
    int(-4),
    int(-3),
  ]),
  1,
);
assert.equal(await host.spriteState("reverse", "width"), 4);
assert.equal(await host.spriteState("reverse", "height"), 3);
assert.equal(await host.graphics("drawSprite", [int(7), str("reverse")]), 1);
assert.deepEqual(drawnRegion, [8, 5, 4, 3, 0, 0, 4, 3]);
const reverseImage = await host.spriteImage("reverse");
assert.deepEqual(
  reverseImage && { width: reverseImage.width, height: reverseImage.height },
  { width: 4, height: 3 },
);
assert.equal(
  await host.graphics("spriteGetColor", [str("reverse"), int(0), int(0)]),
  0x78123456,
);
assert.deepEqual(sampledPixel, [12, 8]);
assert.equal(
  await host.graphics("spriteCreate", [
    str("partial"),
    int(7),
    int(2),
    int(2),
    int(-5),
    int(4),
  ]),
  1,
);
assert.equal(await host.spriteState("partial", "width"), 5);
assert.equal(await host.spriteState("partial", "height"), 4);
const partialImage = await host.spriteImage("partial");
assert.deepEqual(
  partialImage && { width: partialImage.width, height: partialImage.height },
  { width: 5, height: 4 },
);
assert.deepEqual(drawnRegion, [0, 2, 2, 4, 3, 0, 2, 4]);
await assert.rejects(
  host.graphics("spriteCreate", [
    str("empty"),
    int(7),
    int(1),
    int(1),
    int(0),
    int(2),
  ]),
  /does not intersect/,
);
await assert.rejects(
  host.graphics("spriteCreate", [
    str("outside2"),
    int(7),
    int(-1),
    int(1),
    int(-2),
    int(2),
  ]),
  /does not intersect/,
);
assert.equal(await host.graphics("spriteDispose", [str("reverse")]), 1);
assert.equal(await host.graphics("spriteDispose", [str("partial")]), 1);
assert.equal(await host.graphics("dispose", [int(7)]), 1);
assert.equal(await host.spriteCreated("runtime"), false);
assert.equal(await host.graphics("spriteDispose", [str("runtime")]), 0);
assert.equal(await host.graphics("create", [int(7), int(20), int(10)]), 1);
assert.equal(await host.spriteCreated("runtime"), true);
assert.equal(await host.graphics("spriteDispose", [str("runtime")]), 1);
assert.equal(await host.spriteCreated("runtime"), false);

assert.equal(
  await host.graphics("spriteAnimeCreate", [str("walk2"), int(30), int(40)]),
  1,
);
assert.equal(
  await host.graphics("spriteAnimeAddFrame", [
    str("walk2"),
    int(7),
    int(1),
    int(2),
    int(10),
    int(6),
    int(-3),
    int(4),
    int(120),
  ]),
  1,
);
assert.equal(
  await host.graphics("spriteAnimeAddFrame", [
    str("walk2"),
    int(7),
    int(1),
    int(2),
    int(10),
    int(6),
    int(0),
    int(0),
    int(0),
  ]),
  0,
);
const runtimeAnime = await host.spriteImage("walk2");
assert.deepEqual(
  runtimeAnime && {
    width: runtimeAnime.width,
    height: runtimeAnime.height,
    frames: runtimeAnime.frames?.map(({ width, height, x, y, delay }) => ({
      width,
      height,
      x,
      y,
      delay,
    })),
  },
  {
    width: 30,
    height: 40,
    frames: [{ width: 7, height: 6, x: 0, y: 4, delay: 120 }],
  },
);

assert.equal(
  await host.graphics("spriteAnimeCreate", [str("captured"), int(8), int(8)]),
  1,
);
const capturedIdentity = await host.spriteIdentity("captured");
assert.ok(capturedIdentity?.created);
host.syncSpriteReferences([capturedIdentity.generation]);
assert.equal(await host.graphics("spriteDispose", [str("captured")]), 1);
assert.equal(
  await host.graphics("spriteAnimeCreate", [str("captured"), int(8), int(8)]),
  1,
);
const replacementIdentity = await host.spriteIdentity("captured");
assert.ok(replacementIdentity?.created);
assert.notEqual(capturedIdentity.generation, replacementIdentity.generation);
assert.equal(
  await host.graphics(
    "spriteMove",
    [str("captured"), int(7), int(9)],
    undefined,
    capturedIdentity.generation,
  ),
  1,
);
assert.equal(await host.spriteState("captured", "x"), 0);
assert.equal(await host.spriteState("captured", "y"), 0);
assert.equal(
  await host.graphics(
    "drawSprite",
    [int(7), str("captured")],
    undefined,
    capturedIdentity.generation,
  ),
  1,
);
assert.equal(
  await host.graphics(
    "cbgSetSprite",
    [str("captured"), int(0), int(0), int(1)],
    undefined,
    capturedIdentity.generation,
  ),
  1,
);
assert.equal(
  await host.graphics(
    "spriteMove",
    [str("captured"), int(7), int(9)],
    undefined,
    replacementIdentity.generation,
  ),
  1,
);
assert.equal(await host.spriteState("captured", "x"), 7);
assert.equal(await host.spriteState("captured", "y"), 9);
host.syncSpriteReferences([]);
assert.equal(await host.graphics("spriteDispose", [str("captured")]), 1);

await assert.rejects(
  host.graphics("spriteGetColor", [str("walk2"), int(0), int(0)]),
  /undefined for animated sprites/,
);
assert.equal(await host.graphics("spriteDispose", [str("face")]), 1);
assert.equal(await host.spriteCreated("face"), false);
assert.equal(await host.graphics("spriteDisposeAll", [int(0)]), 0);
assert.equal(await host.spriteCreated("face"), true);
assert.equal(await host.spriteCreated("walk2"), false);
assert.equal(await host.graphics("spriteDisposeAll", [int(1)]), 4);
assert.equal(await host.spriteCreated("face"), false);
assert.equal(await host.spriteCreated("walk"), false);

const failingHost = new ProjectHost(
  {
    ...provider,
    capabilities: { list: true, read: true, write: true, delete: false },
    writable: true,
    async writeFile() {
      throw new Error("write failed");
    },
  },
  () => false,
);
assert.equal(await failingHost.graphics("create", [int(1), int(1), int(1)]), 1);
assert.equal(
  await failingHost.graphics("save", [int(1), int(0), str("img0000.png")]),
  0,
);
failingHost.dispose();

let resolveLateGraphicsBitmap;
let lateGraphicsBitmapCloses = 0;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: () => new Promise((resolve) => {
    resolveLateGraphicsBitmap = () => resolve({
      width: 40,
      height: 30,
      close() {
        lateGraphicsBitmapCloses += 1;
      },
    });
  }),
});
const lateGraphicsHost = new ProjectHost(provider, () => false);
const lateGraphicsLoad = lateGraphicsHost.graphics(
  "createFromFile",
  [int(1), str("face.png")],
);
for (let attempts = 0; !resolveLateGraphicsBitmap && attempts < 100; attempts += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(typeof resolveLateGraphicsBitmap, "function", "GCREATEFROMFILE did not start image decode");
lateGraphicsHost.dispose();
resolveLateGraphicsBitmap();
assert.equal(await lateGraphicsLoad, 0);
assert.equal(await lateGraphicsHost.graphics("created", [int(1)]), 0);
assert.equal(lateGraphicsBitmapCloses, 1);

let resolveLateLoadBitmap;
let lateLoadBitmapCloses = 0;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: () => new Promise((resolve) => {
    resolveLateLoadBitmap = () => resolve({
      width: 40,
      height: 30,
      close() {
        lateLoadBitmapCloses += 1;
      },
    });
  }),
});
const lateLoadHost = new ProjectHost(provider, () => false);
await lateLoadHost.writeFile("img0001.png", Uint8Array.of(1));
const lateLoad = lateLoadHost.graphics(
  "load",
  [int(1), int(1), str("img0001.png")],
);
for (let attempts = 0; !resolveLateLoadBitmap && attempts < 100; attempts += 1) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
assert.equal(typeof resolveLateLoadBitmap, "function", "GLOAD did not start image decode");
lateLoadHost.dispose();
resolveLateLoadBitmap();
assert.equal(await lateLoad, 0);
assert.equal(await lateLoadHost.graphics("created", [int(1)]), 0);
assert.equal(lateLoadBitmapCloses, 1);

Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: originalCreateImageBitmap,
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: originalOffscreenCanvas,
});
Object.defineProperty(globalThis, "Path2D", {
  configurable: true,
  value: originalPath2D,
});

const rejectionCreateImageBitmap = globalThis.createImageBitmap;
const rejectionOffscreenCanvas = globalThis.OffscreenCanvas;
const rejectionFiles = new Map([
  ["resources/sprites.csv", new TextEncoder().encode("Face,face.png\n")],
  ["resources/face.png", Uint8Array.of(1)],
]);
const rejectionProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") {
      return [...rejectionFiles.keys()].map((path) => ({ path, directory: false }));
    }
    return [];
  },
  async readFile(path) {
    return rejectionFiles.get(path)?.slice() ?? null;
  },
};
let rejectEncode = true;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 1, height: 1, close() {} }),
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: class {
    constructor(width, height) {
      this.width = width;
      this.height = height;
    }

    getContext(type) {
      if (type !== "2d") return null;
      return { drawImage() {} };
    }

    async convertToBlob() {
      if (rejectEncode) throw new Error("forced image encode failure");
      return new Blob([new Uint8Array([1])], { type: "image/png" });
    }
  },
});
const rejectionHost = new ProjectHost(rejectionProvider, () => false);
assert.equal(await rejectionHost.spriteImage("face"), null);
assert.equal(await rejectionHost.graphics("create", [int(1), int(1), int(1)]), 1);
assert.equal(await rejectionHost.graphicsImage("1"), null);
rejectEncode = false;
assert.ok(await rejectionHost.spriteImage("face"));
assert.ok(await rejectionHost.graphicsImage("1"));
rejectionHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: rejectionCreateImageBitmap,
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: rejectionOffscreenCanvas,
});

const raceCreateImageBitmap = globalThis.createImageBitmap;
const raceOffscreenCanvas = globalThis.OffscreenCanvas;
const raceFiles = new Map([
  ["img0001.png", Uint8Array.of(1)],
  ["resources/face.png", Uint8Array.of(1)],
]);
let raceReadPath = "";
let releaseRaceRead;
let raceReadStarted;
let raceReadGate = new Promise((resolve) => {
  releaseRaceRead = resolve;
});
const raceRead = new Promise((resolve) => {
  raceReadStarted = resolve;
});
let raceReadHeld = false;
const graphicsRaceHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      if (path === "") return [
        { path: "img0001.png", directory: false },
        { path: "resources", directory: true },
      ];
      if (path === "resources") return [{ path: "resources/face.png", directory: false }];
      return [];
    },
    async readFile(path) {
      if (path === raceReadPath && !raceReadHeld) {
        raceReadHeld = true;
        raceReadStarted();
        await raceReadGate;
      }
      return raceFiles.get(path)?.slice() ?? null;
    },
  },
  () => false,
);
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 2, height: 2, close() {} }),
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: class {
    constructor(width, height) {
      this.width = width;
      this.height = height;
    }

    getContext(type) {
      if (type !== "2d") return null;
      return { drawImage() {} };
    }
  },
});
raceReadPath = "img0001.png";
const raceLoad = graphicsRaceHost.graphics(
  "load",
  [int(1), int(1), str("img0001.png")],
);
await raceRead;
assert.equal(await graphicsRaceHost.graphics("create", [int(1), int(1), int(1)]), 1);
releaseRaceRead();
assert.equal(await raceLoad, 0);
assert.equal(await graphicsRaceHost.graphics("getWidth", [int(1)]), 1);

raceReadPath = "resources/face.png";
raceReadHeld = false;
let releaseSecondRaceRead;
raceReadGate = new Promise((resolve) => {
  releaseSecondRaceRead = resolve;
});
const secondRaceRead = new Promise((resolve) => {
  raceReadStarted = resolve;
});
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 2, height: 2, close() {} }),
});
const raceCreateFromFile = graphicsRaceHost.graphics(
  "createFromFile",
  [int(2), str("face.png")],
);
await secondRaceRead;
assert.equal(await graphicsRaceHost.graphics("create", [int(2), int(1), int(1)]), 1);
releaseSecondRaceRead();
assert.equal(await raceCreateFromFile, 0);
assert.equal(await graphicsRaceHost.graphics("getWidth", [int(2)]), 1);
graphicsRaceHost.dispose();

const overlayRaceOverlay = createMemoryWriteOverlay();
let releaseOverlayRaceDecode;
const overlayRaceDecodeStarted = new Promise((resolve) => {
  Object.defineProperty(globalThis, "createImageBitmap", {
    configurable: true,
    value: () => new Promise((resolveBitmap) => {
      releaseOverlayRaceDecode = () => resolveBitmap({
        width: 2,
        height: 2,
        close() {},
      });
      resolve();
    }),
  });
});
const overlayRaceHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      return path === ""
        ? [{ path: "img0001.png", directory: false }]
        : [];
    },
    async readFile(path) {
      return path === "img0001.png" ? Uint8Array.of(1) : null;
    },
  },
  () => true,
  overlayRaceOverlay,
);
const overlayRaceLoad = overlayRaceHost.graphics(
  "load",
  [int(3), int(1), str("img0001.png")],
);
await overlayRaceDecodeStarted;
replaceMemoryWriteOverlay(
  overlayRaceOverlay,
  new Map([[
    "img0001.png",
    { path: "img0001.png", data: Uint8Array.of(2) },
  ]]),
  new Set(),
);
releaseOverlayRaceDecode();
assert.equal(await overlayRaceLoad, 0);
assert.equal(await overlayRaceHost.graphics("created", [int(3)]), 0);
overlayRaceHost.dispose();

Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: raceCreateImageBitmap,
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: raceOffscreenCanvas,
});

await host.writeFile("dat/chara_Memory.dat", new Uint8Array([1, 2, 3]));
assert.equal(await host.directoryExists("dat"), true);
assert.equal(await host.directoryExists("missing"), false);
assert.deepEqual(await host.listFiles("dat", false), {
  paths: ["dat/chara_Disk.dat", "dat/chara_Memory.dat"],
  found: true,
});
assert.deepEqual(await host.listFiles("dat", true), {
  paths: [
    "dat/chara_Disk.dat",
    "dat/chara_Memory.dat",
    "dat/nested/chara_Deep.dat",
  ],
  found: true,
});
assert.deepEqual(await host.listFiles("missing", false), {
  paths: [],
  found: false,
});
let caseListCalls = 0;
const caseHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      caseListCalls += 1;
      if (path === "") return [{ path: "RESOURCES", directory: true }];
      if (path === "RESOURCES") {
        return [
          { path: "RESOURCES/SPRITES.CSV", directory: false },
          { path: "RESOURCES/Title", directory: true },
        ];
      }
      if (path === "RESOURCES/Title") {
        return [{ path: "RESOURCES/Title/TITLE_3.webp", directory: false }];
      }
      throw new Error(`non-canonical provider path ${path}`);
    },
    async readFile(path) {
      assert.equal(path, "RESOURCES/Title/TITLE_3.webp");
      return new Uint8Array([3]);
    },
  },
  () => false,
);
assert.deepEqual(await caseHost.listFiles("resources/title", false), {
  paths: ["RESOURCES/Title/TITLE_3.webp"],
  found: true,
});
assert.equal(await caseHost.directoryExists("resources/title"), true);
assert.equal(await caseHost.directoryExists("resources/sprites.csv"), false);
assert.deepEqual(await caseHost.listFiles("resources/title", true), {
  paths: ["RESOURCES/Title/TITLE_3.webp"],
  found: true,
});
assert.equal(await caseHost.readFile("resources/title"), null);
assert.deepEqual(await caseHost.listFiles("resources/sprites.csv", false), {
  paths: [],
  found: false,
});
assert.deepEqual(await caseHost.listFiles("resources/sprites.csv/child", false), {
  paths: [],
  found: false,
});
assert.deepEqual(await caseHost.listFiles("resources", true), {
  paths: ["RESOURCES/SPRITES.CSV", "RESOURCES/Title/TITLE_3.webp"],
  found: true,
});
const listedCaseDirectories = caseListCalls;
assert.deepEqual(
  await caseHost.readFile("resources/title/title_3.webp"),
  new Uint8Array([3]),
);
assert.equal(caseListCalls, listedCaseDirectories);
caseHost.dispose();

const caseDistinctResourceHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") return [
        { path: "resources/Foo", directory: true },
        { path: "resources/foo", directory: true },
      ];
      if (path === "resources/Foo") return [{ path: "resources/Foo/A.PNG", directory: false }];
      if (path === "resources/foo") return [{ path: "resources/foo/B.PNG", directory: false }];
      return [];
    },
  },
  () => false,
);
assert.deepEqual(await caseDistinctResourceHost.listFiles("resources", true), {
  paths: ["resources/Foo/A.PNG", "resources/foo/B.PNG"],
  found: true,
});
caseDistinctResourceHost.dispose();

const overlayLimitHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") {
        return [
          { path: "resources/a.png", directory: false },
          { path: "resources/b.png", directory: false },
        ];
      }
      return [];
    },
  },
  () => true,
);
await overlayLimitHost.writeFile("RESOURCES/A.PNG", Uint8Array.of(1));
assert.deepEqual(
  await overlayLimitHost.listFiles("resources", true, { directories: 1, files: 2 }),
  { paths: ["RESOURCES/A.PNG", "resources/b.png"], found: true },
);
overlayLimitHost.dispose();

const spritePrefetchDecoder = globalThis.createImageBitmap ?? (async () => ({
  width: 40,
  height: 30,
  close() {},
}));
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 40, height: 30, close() {} }),
});
let spriteHeaderReads = 0;
let activeSpriteHeaderReads = 0;
let maximumSpriteHeaderReads = 0;
const spriteHeader = Uint8Array.from([
  0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44,
  0x52, 0, 0, 0, 40, 0, 0, 0, 30,
]);
const spritePrefetchHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") {
        return [
          { path: "resources/sprites.csv", directory: false },
          ...Array.from({ length: 40 }, (_, index) => ({
            path: `resources/${index}.png`,
            directory: false,
          })),
        ];
      }
      return [];
    },
    async readFile(path) {
      if (path === "resources/sprites.csv") {
        return new TextEncoder().encode(
          Array.from(
            { length: 40 },
            (_, index) => `S${index},${index}.png,0,0,1,1`,
          ).join("\n"),
        );
      }
      activeSpriteHeaderReads += 1;
      spriteHeaderReads += 1;
      maximumSpriteHeaderReads = Math.max(
        maximumSpriteHeaderReads,
        activeSpriteHeaderReads,
      );
      await new Promise((resolve) => setTimeout(resolve, 5));
      activeSpriteHeaderReads -= 1;
      return spriteHeader;
    },
  },
  () => false,
);
assert.equal(await spritePrefetchHost.spriteCreated("S0"), true);
while (activeSpriteHeaderReads > 0) {
  await new Promise((resolve) => setTimeout(resolve, 5));
}
assert.equal(spriteHeaderReads, 1);
assert.equal(maximumSpriteHeaderReads, 1);
spritePrefetchHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: spritePrefetchDecoder,
});

assert.deepEqual(
  await host.readFile("DAT/CHARA_MEMORY.DAT"),
  new Uint8Array([1, 2, 3]),
);
await host.deleteFile("DAT/CHARA_MEMORY.DAT");
assert.equal(await host.readFile("dat/chara_Memory.dat"), null);
assert.deepEqual(await host.listFiles("dat", false), {
  paths: ["dat/chara_Disk.dat"],
  found: true,
});
await host.writeFile("dat/chara_Memory.dat", new Uint8Array([4, 5]));
assert.deepEqual(
  await host.readFile("dat/chara_Memory.dat"),
  new Uint8Array([4, 5]),
);
await host.deleteFile("dat/chara_Memory.dat");
await host.deleteFile("dat/chara_Memory.dat");

const sharedOverlay = createMemoryWriteOverlay();
const firstMemoryHost = new ProjectHost(provider, () => true, sharedOverlay);
await firstMemoryHost.writeFile("sav/shared.sav", new Uint8Array([7, 8]));
const cancelledMemoryMutation = new AbortController();
cancelledMemoryMutation.abort();
await assert.rejects(
  firstMemoryHost.writeFile(
    "sav/cancelled.sav",
    Uint8Array.of(9),
    cancelledMemoryMutation.signal,
  ),
  { name: "AbortError" },
);
await assert.rejects(
  firstMemoryHost.deleteFile("sav/shared.sav", cancelledMemoryMutation.signal),
  { name: "AbortError" },
);
assert.equal(await firstMemoryHost.readFile("sav/cancelled.sav"), null);
assert.deepEqual(
  await firstMemoryHost.readFile("sav/shared.sav"),
  Uint8Array.of(7, 8),
);
const secondMemoryHost = new ProjectHost(provider, () => true, sharedOverlay);
assert.deepEqual(
  await secondMemoryHost.readFile("SAV/SHARED.SAV"),
  new Uint8Array([7, 8]),
);

const conditionalMemoryAbort = new AbortController();
const conditionalMemoryOverlay = createMemoryWriteOverlay();
let conditionalReadCount = 0;
let releaseConditionalRead;
let conditionalReadStarted;
const conditionalReadReady = new Promise((resolve) => {
  conditionalReadStarted = resolve;
});
const conditionalMemoryProvider = {
  ...provider,
  async list(path) {
    return path === ""
      ? [{ path: "emuera.log", directory: false }]
      : [];
  },
  async readFile() {
    if (conditionalReadCount++ !== 1) return Uint8Array.of(1);
    conditionalReadStarted();
    return new Promise((resolve) => {
      releaseConditionalRead = () => {
        resolve(Uint8Array.of(1));
        queueMicrotask(() => conditionalMemoryAbort.abort());
      };
    });
  },
};
const conditionalMemoryHost = new ProjectHost(
  conditionalMemoryProvider,
  () => true,
  conditionalMemoryOverlay,
);
const conditionalMemoryPrepared = await conditionalMemoryHost.prepareWrite("emuera.log");
const conditionalMemoryWrite = conditionalMemoryHost.writePreparedFile(
  Uint8Array.of(2),
  conditionalMemoryPrepared,
  conditionalMemoryAbort.signal,
);
await conditionalReadReady;
releaseConditionalRead();
await assert.rejects(conditionalMemoryWrite, { name: "AbortError" });
assert.equal(conditionalMemoryOverlay.files.has("emuera.log"), false);
conditionalMemoryHost.dispose();

const diskHost = new ProjectHost(provider, () => false);
await diskHost.writeFile("sav/save01.sav", new Uint8Array([6]));
assert.deepEqual(
  await diskHost.readFile("sav/save01.sav"),
  new Uint8Array([6]),
);
await diskHost.deleteFile("sav/save01.sav");
assert.equal(await diskHost.readFile("sav/save01.sav"), null);

const persistentWrites = [];
const releasedWrites = [];
const atomicHost = new ProjectHost({
  ...provider,
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list() { return []; },
  async writeFile() { assert.fail("persistent host bypassed atomic write"); },
  async writeFileAtomic(path, data) {
    persistentWrites.push([path, [...data]]);
  },
  releaseFileWriteOwnership(path, data) {
    releasedWrites.push([path, data]);
  },
}, () => false);
const atomicPayload = Uint8Array.of(4, 5);
await atomicHost.writeFile("sav/atomic.sav", atomicPayload);
assert.deepEqual(persistentWrites, [["sav/atomic.sav", [4, 5]]]);
assert.equal(releasedWrites.length, 1);
assert.equal(releasedWrites[0][0], "sav/atomic.sav");
assert.equal(releasedWrites[0][1], atomicPayload);

const casFiles = new Map([["output.log", Uint8Array.of(1)]]);
let injectConcurrentWrite = true;
const casHost = new ProjectHost({
  ...provider,
  writable: true,
  capabilities: { list: true, read: true, write: true, delete: true },
  async list(path) {
    return path ? [] : [...casFiles.keys()].map((path) => ({ path, directory: false }));
  },
  async readFile(path) { return casFiles.get(path)?.slice() ?? null; },
  async writeFileIfUnchanged(path, data, expected) {
    if (injectConcurrentWrite) {
      injectConcurrentWrite = false;
      casFiles.set(path, Uint8Array.of(2));
    }
    const current = casFiles.get(path);
    if (!current || current.length !== expected.length || current.some((value, index) => value !== expected[index])) {
      return false;
    }
    casFiles.set(path, data.slice());
    return true;
  },
  async writeFileIfMissing(path, data) {
    if (casFiles.has(path)) return false;
    casFiles.set(path, data.slice());
    return true;
  },
}, () => false);
const staleOutput = await casHost.prepareWrite("output.log");
assert.equal(await casHost.writePreparedFile(Uint8Array.of(3), staleOutput), false);
assert.deepEqual(casFiles.get("output.log"), Uint8Array.of(2));
assert.equal(
  await casHost.writePreparedFile(Uint8Array.of(3), await casHost.prepareWrite("output.log")),
  true,
);
assert.deepEqual(casFiles.get("output.log"), Uint8Array.of(3));

const cancellationFiles = new Map([["sav/existing.sav", Uint8Array.of(1)]]);
const passedMutationSignals = [];
const cancellationProvider = {
  ...provider,
  async list(path) {
    if (path === "") return [{ path: "sav", directory: true }];
    if (path === "sav") {
      return [...cancellationFiles.keys()].map((path) => ({
        path,
        directory: false,
      }));
    }
    return [];
  },
  async writeFile(path, data, signal) {
    passedMutationSignals.push(signal);
    cancellationFiles.set(path, data.slice());
  },
  async deleteFile(path, signal) {
    passedMutationSignals.push(signal);
    cancellationFiles.delete(path);
  },
};
const cancellationHost = new ProjectHost(cancellationProvider, () => false);
const liveMutation = new AbortController();
await cancellationHost.writeFile(
  "sav/new.sav",
  Uint8Array.of(2),
  liveMutation.signal,
);
await cancellationHost.deleteFile("sav/existing.sav", liveMutation.signal);
assert.equal(passedMutationSignals.length, 2);
assert.ok(passedMutationSignals.every((signal) => signal instanceof AbortSignal));
assert.ok(passedMutationSignals.every((signal) => signal !== liveMutation.signal));

let releaseMutationList;
let mutationLists = 0;
let cancelledProviderWrites = 0;
const deferredMutationHost = new ProjectHost(
  {
    ...provider,
    async list() {
      mutationLists += 1;
      if (mutationLists !== 1) return [];
      await new Promise((resolve) => {
        releaseMutationList = resolve;
      });
      return [];
    },
    async writeFile() {
      cancelledProviderWrites += 1;
    },
  },
  () => false,
);
const deferredMutation = new AbortController();
const deferredWrite = deferredMutationHost.writeFile(
  "cancelled.sav",
  Uint8Array.of(3),
  deferredMutation.signal,
);
while (!releaseMutationList) await new Promise((resolve) => setTimeout(resolve, 0));
deferredMutation.abort();
releaseMutationList();
await assert.rejects(deferredWrite, { name: "AbortError" });
assert.equal(cancelledProviderWrites, 0);
cancellationHost.dispose();
deferredMutationHost.dispose();

const createPersistentSpriteHost = (
  write = async (files, path, data) => {
    files.set(path, data.slice());
  },
  remove = async (files, path) => {
    files.delete(path);
  },
) => {
  const files = new Map([
    ["resources/sprites.csv", new TextEncoder().encode("Face,face.png\n")],
    ["resources/face.png", pngWithDimensions(1, 1)],
  ]);
  const host = new ProjectHost(
    {
      ...provider,
      writable: true,
      capabilities: { list: true, read: true, write: true, delete: true },
      async list(path) {
        if (path === "") return [{ path: "resources", directory: true }];
        if (path === "resources") {
          return [...files.keys()].map((path) => ({ path, directory: false }));
        }
        return [];
      },
      async readFile(path) {
        return files.get(path)?.slice() ?? null;
      },
      async writeFile(path, data, signal) {
        await write(files, path, data, signal);
      },
      async deleteFile(path, signal) {
        await remove(files, path, signal);
      },
    },
    () => false,
  );
  return { files, host };
};
const disposePersistentStaticSprite = async (host) => {
  assert.equal(await host.spriteCreated("face"), true);
  assert.equal(await host.graphics("spriteDispose", [str("face")]), 1);
  assert.equal(await host.spriteCreated("face"), false);
};

for (const [operation, createHost] of [
  [
    "write",
    () => createPersistentSpriteHost(async () => {
      throw new Error("write failed");
    }),
  ],
  [
    "delete",
    () => createPersistentSpriteHost(undefined, async () => {
      throw new Error("delete failed");
    }),
  ],
]) {
  const { host } = createHost();
  await disposePersistentStaticSprite(host);
  await assert.rejects(
    operation === "write"
      ? host.writeFile("resources/face.png", pngWithDimensions(2, 2))
      : host.deleteFile("resources/face.png"),
    /failed/,
  );
  assert.equal(await host.spriteCreated("face"), false);
  host.dispose();
}

for (const operation of ["write", "delete"]) {
  let release;
  const started = new Promise((resolve) => {
    release = resolve;
  });
  let began;
  const begun = new Promise((resolve) => {
    began = resolve;
  });
  const waitForAbort = async (_files, _path, ...args) => {
    const signal = args.at(-1);
    began();
    await started;
    signal.throwIfAborted();
  };
  const { host } = operation === "write"
    ? createPersistentSpriteHost(waitForAbort)
    : createPersistentSpriteHost(undefined, waitForAbort);
  await disposePersistentStaticSprite(host);
  const controller = new AbortController();
  const mutation = operation === "write"
    ? host.writeFile("resources/face.png", pngWithDimensions(2, 2), controller.signal)
    : host.deleteFile("resources/face.png", controller.signal);
  await begun;
  controller.abort();
  release();
  await assert.rejects(mutation, { name: "AbortError" });
  assert.equal(await host.spriteCreated("face"), false);
  host.dispose();
}

let allowSpriteWrite;
const spriteWriteAllowed = new Promise((resolve) => {
  allowSpriteWrite = resolve;
});
let finishSpriteWrite;
const spriteWriteFinished = new Promise((resolve) => {
  finishSpriteWrite = resolve;
});
let spriteWriteBegan;
const spriteWriteStarted = new Promise((resolve) => {
  spriteWriteBegan = resolve;
});
let spriteWriteCommitted;
const spriteWriteCommit = new Promise((resolve) => {
  spriteWriteCommitted = resolve;
});
const { host: delayedSpriteHost } = createPersistentSpriteHost(
  async (files, path, data) => {
    spriteWriteBegan();
    await spriteWriteAllowed;
    files.set(path, data.slice());
    spriteWriteCommitted();
    await spriteWriteFinished;
  },
);
assert.equal(await delayedSpriteHost.spriteCreated("face"), true);
const delayedSpriteWrite = delayedSpriteHost.writeFile(
  "resources/sprites.csv",
  new TextEncoder().encode("Updated,face.png\n"),
);
await spriteWriteStarted;
assert.equal(await delayedSpriteHost.spriteCreated("face"), true);
allowSpriteWrite();
await spriteWriteCommit;
assert.equal(await delayedSpriteHost.spriteCreated("face"), false);
finishSpriteWrite();
await delayedSpriteWrite;
assert.equal(await delayedSpriteHost.spriteCreated("updated"), true);
delayedSpriteHost.dispose();

let releaseStaleSpriteRead;
let staleSpriteReadStarted;
const staleSpriteRead = new Promise((resolve) => {
  staleSpriteReadStarted = resolve;
});
const staleSpriteReadGate = new Promise((resolve) => {
  releaseStaleSpriteRead = resolve;
});
const staleSpriteFiles = new Map([
  ["resources/sprites.csv", new TextEncoder().encode("Face,face.png\n")],
  ["resources/face.png", pngWithDimensions(1, 1)],
]);
const originalMutationCreateImageBitmap = globalThis.createImageBitmap;
const originalMutationOffscreenCanvas = globalThis.OffscreenCanvas;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 1, height: 1, close() {} }),
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: class {
    constructor(width, height) {
      this.width = width;
      this.height = height;
    }

    getContext(type) {
      if (type !== "2d") return null;
      return { drawImage() {} };
    }

    async convertToBlob() {
      return new Blob([new Uint8Array([1])], { type: "image/png" });
    }
  },
});
let staleSpriteReadSnapshot;
const staleSpriteHost = new ProjectHost(
  {
    ...provider,
    writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") {
        return [...staleSpriteFiles.keys()].map((path) => ({ path, directory: false }));
      }
      return [];
    },
    async readFile(path) {
      if (path === "resources/sprites.csv" && !staleSpriteReadSnapshot) {
        staleSpriteReadSnapshot = staleSpriteFiles.get(path)?.slice();
        staleSpriteReadStarted();
        await staleSpriteReadGate;
        return staleSpriteReadSnapshot?.slice() ?? null;
      }
      return staleSpriteFiles.get(path)?.slice() ?? null;
    },
    async writeFile(path, data) {
      staleSpriteFiles.set(path, data.slice());
    },
    async deleteFile(path) {
      staleSpriteFiles.delete(path);
    },
  },
  () => false,
);
const staleSpriteImage = staleSpriteHost.spriteImage("face");
await staleSpriteRead;
const staleSpriteWrite = staleSpriteHost.writeFile(
  "resources/sprites.csv",
  new TextEncoder().encode("Updated,face.png\n"),
);
await staleSpriteWrite;
releaseStaleSpriteRead();
assert.equal(await staleSpriteImage, null);
assert.equal(await staleSpriteHost.spriteCreated("face"), false);
assert.equal(await staleSpriteHost.spriteCreated("updated"), true);
staleSpriteHost.dispose();

const conditionalSpriteFiles = new Map([
  ["resources/sprites.csv", new TextEncoder().encode("Face,face.png\n")],
  ["resources/face.png", pngWithDimensions(1, 1)],
]);
let conditionalSpriteSnapshot;
let releaseConditionalSpriteRead;
let conditionalSpriteReadStarted;
const conditionalSpriteRead = new Promise((resolve) => {
  conditionalSpriteReadStarted = resolve;
});
const conditionalSpriteReadGate = new Promise((resolve) => {
  releaseConditionalSpriteRead = resolve;
});
const conditionalSpriteHost = new ProjectHost(
  {
    ...provider,
    writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list(path) {
      if (path === "") return [{ path: "resources", directory: true }];
      if (path === "resources") {
        return [...conditionalSpriteFiles.keys()].map((path) => ({ path, directory: false }));
      }
      return [];
    },
    async readFile(path) {
      if (path === "resources/sprites.csv" && !conditionalSpriteSnapshot) {
        conditionalSpriteSnapshot = conditionalSpriteFiles.get(path)?.slice();
        conditionalSpriteReadStarted();
        await conditionalSpriteReadGate;
        return conditionalSpriteSnapshot?.slice() ?? null;
      }
      return conditionalSpriteFiles.get(path)?.slice() ?? null;
    },
    async writeFileIfUnchanged(path, data, expected) {
      if (path !== "resources/sprites.csv" || !conditionalSpriteSnapshot ||
        !expected.every((value, index) => value === conditionalSpriteSnapshot[index]) ||
        expected.byteLength !== conditionalSpriteSnapshot.byteLength) {
        return false;
      }
      conditionalSpriteFiles.set(path, data.slice());
      return true;
    },
    async deleteFile(path) {
      conditionalSpriteFiles.delete(path);
    },
  },
  () => false,
);
const conditionalStaleImage = conditionalSpriteHost.spriteImage("face");
await conditionalSpriteRead;
const conditionalPrepared = await conditionalSpriteHost.prepareWrite("resources/sprites.csv");
const conditionalWrite = conditionalSpriteHost.writePreparedFile(
  new TextEncoder().encode("Updated,face.png\n"),
  conditionalPrepared,
);
assert.equal(await conditionalWrite, true);
releaseConditionalSpriteRead();
assert.equal(await conditionalStaleImage, null);
assert.equal(await conditionalSpriteHost.spriteCreated("face"), false);
assert.equal(await conditionalSpriteHost.spriteCreated("updated"), true);
conditionalSpriteHost.dispose();

const originalSpriteCreateObjectUrl = URL.createObjectURL;
const originalSpriteRevokeObjectUrl = URL.revokeObjectURL;
const spriteUrls = [];
let spriteUrlCounter = 0;
let releaseTrackedSpriteWrite;
let trackedSpriteWriteStarted;
const trackedSpriteWrite = new Promise((resolve) => {
  trackedSpriteWriteStarted = resolve;
});
const trackedSpriteWriteGate = new Promise((resolve) => {
  releaseTrackedSpriteWrite = resolve;
});
Object.defineProperty(URL, "createObjectURL", {
  configurable: true,
  value: () => `blob:sprite-${spriteUrlCounter++}`,
});
Object.defineProperty(URL, "revokeObjectURL", {
  configurable: true,
  value: (url) => spriteUrls.push(url),
});
const { host: trackedSpriteHost } = createPersistentSpriteHost(
  async (files, path, data) => {
    trackedSpriteWriteStarted();
    await trackedSpriteWriteGate;
    files.set(path, data.slice());
  },
);
const trackedSpriteMutation = trackedSpriteHost.writeFile(
  "resources/sprites.csv",
  new TextEncoder().encode("Updated,face.png\n"),
);
await trackedSpriteWrite;
const trackedSpriteImage = await trackedSpriteHost.spriteImage("face");
assert.ok(trackedSpriteImage?.url);
releaseTrackedSpriteWrite();
await trackedSpriteMutation;
await new Promise((resolve) => queueMicrotask(resolve));
assert.ok(spriteUrls.includes(trackedSpriteImage.url));
assert.ok(await trackedSpriteHost.spriteImage("updated"));
trackedSpriteHost.dispose();

let releaseReloadWrite;
let reloadWriteStarted;
const reloadWrite = new Promise((resolve) => {
  reloadWriteStarted = resolve;
});
const reloadWriteGate = new Promise((resolve) => {
  releaseReloadWrite = resolve;
});
const { host: reloadOverlapHost } = createPersistentSpriteHost(
  async (files, path, data) => {
    reloadWriteStarted();
    await reloadWriteGate;
    files.set(path, data.slice());
  },
);
const reloadMutation = reloadOverlapHost.writeFile(
  "resources/sprites.csv",
  new TextEncoder().encode("Updated,face.png\n"),
);
await reloadWrite;
const previousReloadImage = await reloadOverlapHost.spriteImage("face");
assert.ok(previousReloadImage?.url);
const reloadTransaction = await reloadOverlapHost.prepareResourceReload();
const refreshedReloadImage = await reloadOverlapHost.spriteImage("face");
assert.ok(refreshedReloadImage?.url);
assert.notEqual(refreshedReloadImage.url, previousReloadImage.url);
reloadTransaction.rollback();
releaseReloadWrite();
await reloadMutation;
await new Promise((resolve) => queueMicrotask(resolve));
assert.ok(spriteUrls.includes(previousReloadImage.url));
assert.ok(spriteUrls.includes(refreshedReloadImage.url));
reloadOverlapHost.dispose();

for (const count of [127, 128]) {
  const { files, host } = createPersistentSpriteHost();
  files.set("resources/sprites.csv", new TextEncoder().encode(
    Array.from({ length: 129 }, (_, index) => `S${index},face.png`).join("\n"),
  ));
  const old = await Promise.all(Array.from({ length: count }, (_, index) => host.spriteImage(`S${index}`)));
  assert.ok(old.every((image) => image?.url));
  const transaction = await host.prepareResourceReload();
  const candidate = await Promise.all(Array.from({ length: 128 }, (_, index) => host.spriteImage(`S${index}`)));
  assert.ok(candidate.every((image) => image?.url));
  assert.equal(await host.spriteImage("S128"), null);
  const rejectedUrls = candidate.map((image) => image.url);
  transaction.rollback();
  await new Promise((resolve) => queueMicrotask(resolve));
  assert.ok(rejectedUrls.every((url) => spriteUrls.includes(url)));
  assert.equal((await host.spriteImage("S0")).url, old[0].url);
  const committed = await host.prepareResourceReload();
  const promoted = await Promise.all(Array.from({ length: 128 }, (_, index) => host.spriteImage(`S${index}`)));
  assert.ok(promoted.every((image) => image?.url));
  assert.equal(committed.commit(), true);
  await new Promise((resolve) => queueMicrotask(resolve));
  assert.ok(old.every((image) => spriteUrls.includes(image.url)));
  assert.equal(await host.spriteImage("S128"), null);
  host.dispose();
}
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: originalMutationCreateImageBitmap,
});
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: originalMutationOffscreenCanvas,
});
Object.defineProperty(URL, "createObjectURL", {
  configurable: true,
  value: originalSpriteCreateObjectUrl,
});
Object.defineProperty(URL, "revokeObjectURL", {
  configurable: true,
  value: originalSpriteRevokeObjectUrl,
});

const casePersistentFiles = new Map([
  ["SAV/SAVE01.SAV", Uint8Array.of(1)],
  ["SAV/save01.sav", Uint8Array.of(2)],
]);
const casePersistentWrites = [];
const casePersistentDeletes = [];
const casePersistentHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      if (path === "") return [{ path: "SAV", directory: true }];
      if (path === "SAV") return [...casePersistentFiles.keys()].map((path) => ({ path, directory: false }));
      return [];
    },
    async readFile(path) {
      return casePersistentFiles.get(path) ?? null;
    },
    async writeFile(path, data) {
      casePersistentWrites.push(path);
      casePersistentFiles.set(path, data.slice());
    },
    async deleteFile(path) {
      casePersistentDeletes.push(path);
      casePersistentFiles.delete(path);
    },
  },
  () => false,
);
await casePersistentHost.writeFile("sav/save01.sav", Uint8Array.of(3));
assert.deepEqual(casePersistentWrites, ["SAV/save01.sav"]);
assert.deepEqual(casePersistentDeletes, ["SAV/SAVE01.SAV"]);
assert.equal(casePersistentFiles.has("SAV/SAVE01.SAV"), false);
await casePersistentHost.writeFile("sav/new.sav", Uint8Array.of(4));
assert.equal(casePersistentWrites.at(-1), "SAV/new.sav");
await casePersistentHost.deleteFile("sav/SAVE01.sav");
assert.deepEqual(casePersistentDeletes.sort(), ["SAV/SAVE01.SAV", "SAV/save01.sav"]);
assert.equal(casePersistentFiles.has("SAV/SAVE01.SAV"), false);
assert.equal(casePersistentFiles.has("SAV/save01.sav"), false);
casePersistentHost.dispose();

let saveListings = 0;
const slotFiles = new Map([["Save00.sav", Uint8Array.of(1)]]);
const slotHost = new ProjectHost({
  ...provider,
  kind: "local",
  writable: true,
  async list() {
    saveListings++;
    return [...slotFiles.keys()].map(path => ({ path, directory: false }));
  },
  async readFile(path) { return slotFiles.get(path) ?? null; },
}, () => false);
const scanSlots = slotHost.createSaveHeaderReader();
const scanSignal = new AbortController().signal;
assert.deepEqual(await scanSlots("save00.sav", scanSignal), Uint8Array.of(1));
assert.equal(await scanSlots("save01.sav", scanSignal), null);
assert.equal(await scanSlots("save99.sav", scanSignal), null);
assert.equal(saveListings, 1);
slotFiles.set("save00.sav", Uint8Array.of(2));
slotFiles.set("save01.sav", Uint8Array.of(3));
assert.deepEqual(await slotHost.readFile("save00.sav"), Uint8Array.of(2));
assert.deepEqual(await slotHost.createSaveHeaderReader()("save01.sav", scanSignal), Uint8Array.of(3));
slotHost.dispose();

let staleDirectory = "SAV";
const staleFiles = new Map([["SAV/existing.sav", Uint8Array.of(1)]]);
const staleWrites = [];
const staleCacheHost = new ProjectHost(
  {
    ...provider,
    async list(path) {
      if (path === "") return [{ path: staleDirectory, directory: true }];
      if (path === staleDirectory) {
        return [...staleFiles.keys()]
          .filter((path) => path.startsWith(`${staleDirectory}/`))
          .map((path) => ({ path, directory: false }));
      }
      return [];
    },
    async readFile(path) {
      return staleFiles.get(path) ?? null;
    },
    async writeFile(path, data) {
      staleWrites.push(path);
      staleFiles.set(path, data.slice());
    },
    async deleteFile(path) {
      staleFiles.delete(path);
    },
  },
  () => false,
);
assert.deepEqual(await staleCacheHost.readFile("sav/existing.sav"), Uint8Array.of(1));
staleDirectory = "sav";
staleFiles.delete("SAV/existing.sav");
staleFiles.set("sav/existing.sav", Uint8Array.of(1));
assert.deepEqual(await staleCacheHost.readFile("sav/existing.sav"), Uint8Array.of(1));
await staleCacheHost.writeFile("sav/new.sav", Uint8Array.of(2));
assert.deepEqual(staleWrites, ["sav/new.sav"]);
assert.equal(staleFiles.has("SAV/new.sav"), false);
staleCacheHost.dispose();
await assert.rejects(host.listFiles("../dat", false), /unsafe provider path/);

const originalAudio = globalThis.Audio;
const originalCreateObjectUrl = URL.createObjectURL;
const originalRevokeObjectUrl = URL.revokeObjectURL;
const revoked = [];

class TestAudio extends EventTarget {
  static instances = [];
  static rejectNext = false;
  static deferNext = false;
  static abortAfterPlay = null;
  static finishDeferred = null;

  constructor(src) {
    super();
    this.src = src;
    this.currentTime = 0;
    this.loop = false;
    this.volume = 1;
    this.playCount = 0;
    this.paused = false;
    TestAudio.instances.push(this);
  }

  play() {
    this.playCount += 1;
    if (TestAudio.abortAfterPlay) {
      const controller = TestAudio.abortAfterPlay;
      TestAudio.abortAfterPlay = null;
      return {
        then(resolve) {
          resolve(true);
          queueMicrotask(() => controller.abort());
        },
      };
    }
    if (TestAudio.rejectNext) {
      TestAudio.rejectNext = false;
      return Promise.reject(new Error("decode failed"));
    }
    if (TestAudio.deferNext) {
      TestAudio.deferNext = false;
      return new Promise((resolve) => {
        TestAudio.finishDeferred = resolve;
      });
    }
    return Promise.resolve();
  }

  pause() {
    this.paused = true;
  }

  removeAttribute(name) {
    if (name === "src") this.src = "";
  }
}

Object.defineProperty(globalThis, "Audio", {
  configurable: true,
  value: TestAudio,
});
Object.defineProperty(URL, "createObjectURL", {
  configurable: true,
  value: () => `blob:test-${TestAudio.instances.length}`,
});
Object.defineProperty(URL, "revokeObjectURL", {
  configurable: true,
  value: (url) => revoked.push(url),
});

await host.writeFile("sound/repeat.wav", new Uint8Array([1]));
assert.equal(await host.audio("playSound", "repeat.wav", 3), 1);
const repeated = TestAudio.instances.at(-1);
assert.equal(repeated.loop, false);
assert.equal(repeated.playCount, 1);
repeated.dispatchEvent(new Event("ended"));
repeated.dispatchEvent(new Event("ended"));
assert.equal(repeated.playCount, 3);
assert.deepEqual(revoked, []);
repeated.dispatchEvent(new Event("ended"));
assert.deepEqual(revoked, [repeated.src]);

assert.equal(await host.audio("playSound", "repeat.wav", 3), 1);
const stoppedRepeat = TestAudio.instances.at(-1);
await host.audio("stopSound", null, null);
const stoppedPlayCount = stoppedRepeat.playCount;
stoppedRepeat.dispatchEvent(new Event("ended"));
assert.equal(stoppedRepeat.playCount, stoppedPlayCount);

assert.equal(await host.audio("playSound", "repeat.wav", 3), 1);
const rejectedRepeat = TestAudio.instances.at(-1);
TestAudio.rejectNext = true;
rejectedRepeat.dispatchEvent(new Event("ended"));
await Promise.resolve();
await Promise.resolve();
assert.equal(rejectedRepeat.paused, true);
assert.equal(rejectedRepeat.src, "");

assert.equal(await host.audio("playSound", "repeat.wav", -1), 1);
const clamped = TestAudio.instances.at(-1);
clamped.dispatchEvent(new Event("ended"));
assert.equal(clamped.playCount, 1);

assert.equal(await host.audio("playSound", "repeat.wav", 0xffff_ffffn), 1);
const wrappedLoop = TestAudio.instances.at(-1);
assert.equal(wrappedLoop.loop, true);

assert.equal(await host.audio("playSound", "repeat.wav", 1), 1);
const activeSound = TestAudio.instances.at(-1);
await host.audio("setSoundVolume", null, 25);
assert.equal(activeSound.volume, 0.25);
await host.audio("setSoundVolume", null, 0xffff_ffffn);
assert.equal(activeSound.volume, 0);

assert.equal(await host.audio("playBgm", "repeat.wav", null), 1);
const bgm = TestAudio.instances.at(-1);
assert.equal(bgm.loop, true);
assert.equal(await host.audio("playBgm", "missing.wav", null), 0);
assert.equal(bgm.paused, false);
await host.audio("setBgmVolume", null, 75);
assert.equal(bgm.volume, 0.75);
await host.audio("stopSound", null, null);
assert.equal(activeSound.paused, true);
assert.equal(bgm.paused, false);
await host.audio("stopBgm", null, null);
assert.equal(bgm.paused, true);

TestAudio.finishDeferred = null;
TestAudio.deferNext = true;
const supersededBgmPlay = host.audio("playBgm", "repeat.wav", null);
while (!TestAudio.finishDeferred) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
const supersededBgm = TestAudio.instances.at(-1);
await host.audio("setBgmVolume", null, 42);
assert.equal(supersededBgm.volume, 0.42);
assert.equal(await host.audio("playBgm", "repeat.wav", null), 1);
const latestBgm = TestAudio.instances.at(-1);
assert.equal(latestBgm.volume, 0.42);
assert.equal(await supersededBgmPlay, 0);
TestAudio.finishDeferred();
assert.equal(supersededBgm.paused, true);
assert.equal(supersededBgm.src, "");
assert.equal(latestBgm.paused, false);
await host.audio("stopBgm", null, null);

const soundSlotStart = TestAudio.instances.length;
for (let index = 0; index < 11; index += 1) {
  assert.equal(await host.audio("playSound", "repeat.wav", 1), 1);
}
const soundSlots = TestAudio.instances.slice(soundSlotStart);
assert.equal(soundSlots.length, 11);
assert.equal(soundSlots[0]?.paused, true);
assert.equal(soundSlots.at(-1)?.paused, false);
const twelfthSound = await host.audio("playSound", "repeat.wav", 1);
assert.equal(twelfthSound, 1);
assert.equal(soundSlots.at(-1)?.paused, true);
assert.equal(TestAudio.instances.at(-1)?.paused, false);
await host.audio("stopSound", null, null);

const middleSlotStart = TestAudio.instances.length;
for (let index = 0; index < 10; index += 1) {
  assert.equal(await host.audio("playSound", "repeat.wav", 1), 1);
}
const middleSlots = TestAudio.instances.slice(middleSlotStart);
middleSlots[5]?.dispatchEvent(new Event("ended"));
assert.equal(await host.audio("playSound", "repeat.wav", 1), 1);
assert.equal(middleSlots[5]?.paused, false);
await host.audio("stopSound", null, null);

const failedReplacementStart = TestAudio.instances.length;
for (let index = 0; index < 10; index += 1) {
  assert.equal(await host.audio("playSound", "repeat.wav", 1), 1);
}
const failedReplacementSlots = TestAudio.instances.slice(failedReplacementStart);
TestAudio.rejectNext = true;
await assert.rejects(host.audio("playSound", "repeat.wav", 1), /unable to play/);
assert.ok(failedReplacementSlots.every(({ paused }) => !paused));
await host.audio("stopSound", null, null);

const abortedReplacementStart = TestAudio.instances.length;
for (let index = 0; index < 10; index += 1) {
  assert.equal(await host.audio("playSound", "repeat.wav", 1), 1);
}
const abortedReplacementSlots = TestAudio.instances.slice(abortedReplacementStart);
TestAudio.finishDeferred = null;
TestAudio.deferNext = true;
const soundReplacementAbort = new AbortController();
const pendingSoundReplacement = host.audio(
  "playSound",
  "repeat.wav",
  1,
  soundReplacementAbort.signal,
);
while (!TestAudio.finishDeferred) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
soundReplacementAbort.abort();
assert.equal(await pendingSoundReplacement, 0);
assert.ok(abortedReplacementSlots.every(({ paused }) => !paused));
TestAudio.finishDeferred();
await host.audio("stopSound", null, null);

assert.equal(await host.audio("playBgm", "repeat.wav", null), 1);
const retainedBgm = TestAudio.instances.at(-1);
TestAudio.finishDeferred = null;
TestAudio.deferNext = true;
const cancelledReplacement = new AbortController();
const cancelledReplacementPlay = host.audio(
  "playBgm",
  "repeat.wav",
  null,
  cancelledReplacement.signal,
);
while (!TestAudio.finishDeferred) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
cancelledReplacement.abort();
assert.equal(await cancelledReplacementPlay, 0);
assert.equal(retainedBgm.paused, false);
TestAudio.finishDeferred();
await host.audio("stopBgm", null, null);

assert.equal(await host.audio("playBgm", "repeat.wav", null), 1);
const boundaryBgm = TestAudio.instances.at(-1);
const boundaryAbort = new AbortController();
TestAudio.abortAfterPlay = boundaryAbort;
assert.equal(
  await host.audio("playBgm", "repeat.wav", null, boundaryAbort.signal),
  0,
);
assert.equal(boundaryBgm.paused, false);
await host.audio("stopBgm", null, null);

TestAudio.finishDeferred = null;
TestAudio.deferNext = true;
const stoppedPendingSoundPlay = host.audio("playSound", "repeat.wav", 1);
while (!TestAudio.finishDeferred) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
const stoppedPendingSound = TestAudio.instances.at(-1);
await host.audio("setSoundVolume", null, 31);
assert.equal(stoppedPendingSound.volume, 0.31);
await host.audio("stopSound", null, null);
assert.equal(await stoppedPendingSoundPlay, 0);
TestAudio.finishDeferred();
assert.equal(stoppedPendingSound.paused, true);
assert.equal(stoppedPendingSound.src, "");

TestAudio.finishDeferred = null;
TestAudio.deferNext = true;
const audioAbort = new AbortController();
const abortedAudioPlay = host.audio(
  "playBgm",
  "repeat.wav",
  null,
  audioAbort.signal,
);
while (!TestAudio.finishDeferred) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
const abortedAudio = TestAudio.instances.at(-1);
const abortedAudioUrl = abortedAudio.src;
audioAbort.abort();
assert.equal(await abortedAudioPlay, 0);
TestAudio.finishDeferred();
assert.equal(abortedAudio.paused, true);
assert.equal(abortedAudio.src, "");
assert.ok(revoked.includes(abortedAudioUrl));

TestAudio.finishDeferred = null;
TestAudio.deferNext = true;
const lateAudioPlay = host.audio("playBgm", "repeat.wav", null);
while (!TestAudio.finishDeferred) {
  await new Promise((resolve) => setTimeout(resolve, 0));
}
const lateAudio = TestAudio.instances.at(-1);
const lateAudioUrl = lateAudio.src;
host.dispose();
TestAudio.finishDeferred();
assert.equal(await lateAudioPlay, 0);
assert.equal(lateAudio.paused, true);
assert.equal(lateAudio.src, "");
assert.ok(revoked.includes(lateAudioUrl));

TestAudio.rejectNext = true;
const postDisposeAudioHost = new ProjectHost(provider, () => true);
await postDisposeAudioHost.writeFile("sound/repeat.wav", new Uint8Array([1]));
await assert.rejects(
  postDisposeAudioHost.audio("playSound", "repeat.wav", 1),
  /unable to play sound\/repeat.wav/,
);
postDisposeAudioHost.dispose();

const originalAudioContext = globalThis.AudioContext;
class TestAudioContext {
  static instances = [];
  state = "running";
  currentTime = 10;
  sampleRate = 48000;
  decodeCalls = 0;
  destination = {};
  sources = [];
  gains = [];
  constructor() { TestAudioContext.instances.push(this); }
  async decodeAudioData() { this.decodeCalls += 1; return { length: 8000, numberOfChannels: 1, duration: 1 }; }
  createBufferSource() {
    const source = {
      loop: false,
      starts: [],
      stops: [],
      onended: null,
      connect(gain) { return gain; },
      disconnect() {},
      start(time) { this.starts.push(time); },
      stop(time) { this.stops.push(time); },
    };
    this.sources.push(source);
    return source;
  }
  createGain() {
    const gain = { gain: { value: 1 }, connect() {}, disconnect() {} };
    this.gains.push(gain);
    return gain;
  }
  async close() { this.state = "closed"; }
}
Object.defineProperty(globalThis, "AudioContext", { configurable: true, value: TestAudioContext });
const continuousAudioHost = new ProjectHost(provider, () => true);
await continuousAudioHost.writeFile("sound/repeat.wav", new Uint8Array([1]));
assert.equal(await continuousAudioHost.audio("playSound", "repeat.wav", 3), 1);
const audioContext = TestAudioContext.instances.at(-1);
const continuousSource = audioContext.sources.at(-1);
assert.equal(continuousSource.loop, true);
assert.deepEqual(continuousSource.starts, [10]);
assert.deepEqual(continuousSource.stops, [13]);
await continuousAudioHost.audio("setSoundVolume", null, 25);
assert.equal(audioContext.gains.at(-1).gain.value, 0.25);
continuousSource.onended();
assert.equal(continuousSource.onended, null);
assert.equal(await continuousAudioHost.audio("playSound", "repeat.wav", 2), 1);
const cancelledSource = audioContext.sources.at(-1);
await continuousAudioHost.audio("stopSound", null, null);
assert.deepEqual(cancelledSource.stops, [12, undefined]);
assert.equal(cancelledSource.onended, null);
audioContext.state = "suspended";
let resumeAudio;
audioContext.resume = () => new Promise((resolve) => { resumeAudio = resolve; });
const suspendedPlay = continuousAudioHost.audio("playSound", "repeat.wav", 2);
while (!resumeAudio) await new Promise((resolve) => setTimeout(resolve, 0));
await continuousAudioHost.audio("stopSound", null, null);
assert.equal(await suspendedPlay, 0);
resumeAudio();
let lateResume;
audioContext.resume = () => new Promise((resolve) => { lateResume = resolve; });
assert.equal(await continuousAudioHost.audio("playSound", "repeat.wav", 2), 1);
const timedOutSource = audioContext.sources.at(-1);
assert.deepEqual(timedOutSource.starts, []);
assert.deepEqual(timedOutSource.stops, [undefined]);
assert.equal(TestAudio.instances.at(-1).playCount, 1);
lateResume();
await Promise.resolve();
assert.deepEqual(timedOutSource.starts, []);
await continuousAudioHost.audio("stopSound", null, null);
audioContext.resume = async () => {};
assert.equal(await continuousAudioHost.audio("playSound", "repeat.wav", 2), 1);
assert.deepEqual(audioContext.sources.at(-1).starts, []);
assert.equal(TestAudio.instances.at(-1).playCount, 1);
await continuousAudioHost.audio("stopSound", null, null);
audioContext.state = "running";
let finishDecode;
audioContext.decodeAudioData = () => new Promise((resolve) => { finishDecode = resolve; });
const decodingPlay = continuousAudioHost.audio("playSound", "repeat.wav", 2);
while (!finishDecode) await new Promise((resolve) => setTimeout(resolve, 0));
await continuousAudioHost.audio("stopSound", null, null);
finishDecode({ length: 8000, numberOfChannels: 1, duration: 1 });
assert.equal(await decodingPlay, 0);
audioContext.decodeAudioData = async () => { throw new Error("unsupported"); };
assert.equal(await continuousAudioHost.audio("playSound", "repeat.wav", 2), 1);
assert.equal(TestAudio.instances.at(-1).playCount, 1);
await continuousAudioHost.audio("stopSound", null, null);
continuousAudioHost.dispose();
assert.equal(audioContext.state, "closed");
const wav = (samples) => {
  const bytes = new Uint8Array(44 + samples * 2);
  const view = new DataView(bytes.buffer);
  const text = (offset, value) => bytes.set(new TextEncoder().encode(value), offset);
  text(0, "RIFF"); view.setUint32(4, bytes.length - 8, true);
  text(8, "WAVEfmt "); view.setUint32(16, 16, true);
  view.setUint16(20, 1, true); view.setUint16(22, 1, true);
  view.setUint32(24, 8000, true); view.setUint32(28, 16000, true);
  view.setUint16(32, 2, true); view.setUint16(34, 16, true);
  text(36, "data"); view.setUint32(40, bytes.length - 44, true);
  return bytes;
};
let soundReads = 0;
let soundData = wav(2_840_000);
assert.equal(wavDecodedSamples(soundData, 48000), 17_040_000);
assert.equal(wavDecodedSamples(soundData, 44100), 15_655_500);
assert.equal(wavDecodedSamples(soundData.subarray(0, 50), 48000), null);
const paddedWav = new Uint8Array(soundData.length + 12);
paddedWav.set(soundData.subarray(0, 12));
paddedWav.set(new TextEncoder().encode("JUNK"), 12);
new DataView(paddedWav.buffer).setUint32(16, 3, true);
paddedWav.set(soundData.subarray(12), 24);
new DataView(paddedWav.buffer).setUint32(4, paddedWav.length - 8, true);
assert.equal(wavDecodedSamples(paddedWav, 48000), 17_040_000);
const extensibleWav = new Uint8Array(soundData.length + 24);
extensibleWav.set(soundData.subarray(0, 36));
const extensibleView = new DataView(extensibleWav.buffer);
extensibleView.setUint32(4, extensibleWav.length - 8, true);
extensibleView.setUint32(16, 40, true);
extensibleView.setUint16(20, 0xfffe, true);
extensibleView.setUint16(36, 22, true);
extensibleView.setUint16(38, 16, true);
extensibleView.setUint32(40, 1, true);
extensibleView.setUint32(44, 1, true);
extensibleWav.set([0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113], 48);
extensibleWav.set(soundData.subarray(36), 60);
assert.equal(wavDecodedSamples(extensibleWav, 48000), 17_040_000);
extensibleWav[55] ^= 1;
assert.equal(wavDecodedSamples(extensibleWav, 48000), null);
const surroundWav = new Uint8Array(68 + 500_000 * 6 * 2);
surroundWav.set(extensibleWav.subarray(0, 68));
surroundWav[55] ^= 1;
const surroundView = new DataView(surroundWav.buffer);
surroundView.setUint32(4, surroundWav.length - 8, true);
surroundView.setUint16(22, 6, true);
surroundView.setUint32(28, 8000 * 6 * 2, true);
surroundView.setUint16(32, 6 * 2, true);
surroundView.setUint32(40, 0x3f, true);
surroundView.setUint32(64, surroundWav.length - 68, true);
assert.equal(wavDecodedSamples(surroundWav, 48000), 18_000_000);
assert.equal(wavDecodedSamples(surroundWav, 44100), 16_537_500);
surroundView.setUint32(40, 0, true);
assert.equal(wavDecodedSamples(surroundWav, 48000), 18_000_000);
surroundView.setUint32(40, 0x1f, true);
assert.equal(wavDecodedSamples(surroundWav, 48000), null);
surroundView.setUint32(40, 0x8000003f, true);
assert.equal(wavDecodedSamples(surroundWav, 48000), null);
surroundView.setUint32(40, 0, true);
const standardSurroundWav = new Uint8Array(surroundWav.length - 24);
standardSurroundWav.set(surroundWav.subarray(0, 36));
standardSurroundWav.set(surroundWav.subarray(60), 36);
const standardSurroundView = new DataView(standardSurroundWav.buffer);
standardSurroundView.setUint32(4, standardSurroundWav.length - 8, true);
standardSurroundView.setUint32(16, 16, true);
standardSurroundView.setUint16(20, 1, true);
assert.equal(wavDecodedSamples(standardSurroundWav, 48000), 18_000_000);
standardSurroundView.setUint16(20, 3, true);
standardSurroundView.setUint16(32, 24, true);
standardSurroundView.setUint16(34, 32, true);
standardSurroundView.setUint32(28, 8000 * 24, true);
assert.equal(wavDecodedSamples(standardSurroundWav, 48000), 9_000_000);
standardSurroundView.setUint16(34, 24, true);
assert.equal(wavDecodedSamples(standardSurroundWav, 48000), null);
standardSurroundView.setUint16(20, 1, true);
standardSurroundView.setUint16(32, 12, true);
standardSurroundView.setUint16(34, 16, true);
standardSurroundView.setUint32(28, 8000 * 12, true);
const compressedWav = wav(10);
new DataView(compressedWav.buffer).setUint16(20, 6, true);
assert.equal(wavDecodedSamples(compressedWav, 48000), null);
const countedSoundProvider = {
  kind: "http", identity: "counted-sound", writable: false,
  capabilities: { list: true, read: true, write: false, delete: false },
  async list(path) {
    if (path === "") return [{ path: "sound", directory: true }];
    return path === "sound" ? [{ path: "sound/long.wav", directory: false }] : [];
  },
  async readFile(path) { if (path !== "sound/long.wav") return null; soundReads += 1; return soundData; },
};
const countedSoundHost = new ProjectHost(countedSoundProvider, () => true);
assert.equal(await countedSoundHost.audio("playSound", "long.wav", 2), 1);
const countedContext = TestAudioContext.instances.at(-1);
assert.equal(countedContext.decodeCalls, 0, "known over-budget PCM does not need decoding");
assert.equal(soundReads, 1, "media fallback reuses the first provider read");
await countedSoundHost.audio("stopSound", null, null);
countedContext.sampleRate = 44100;
assert.equal(await countedSoundHost.audio("playSound", "long.wav", 2), 1);
assert.equal(countedContext.decodeCalls, 1, "PCM admission uses the actual output sample rate");
assert.equal(soundReads, 2);
await countedSoundHost.audio("stopSound", null, null);
countedContext.sampleRate = 48000;
soundData = wav(400);
assert.equal(await countedSoundHost.audio("playSound", "long.wav", 2), 1);
assert.equal(countedContext.decodeCalls, 2, "eligible PCM uses continuous playback");
assert.equal(soundReads, 3);
await countedSoundHost.audio("stopSound", null, null);
soundData = wav(100).subarray(0, 50);
assert.equal(await countedSoundHost.audio("playSound", "long.wav", 2), 1);
assert.equal(countedContext.decodeCalls, 3, "truncated WAV metadata does not establish decoded size");
assert.equal(soundReads, 4);
await countedSoundHost.audio("stopSound", null, null);
countedContext.decodeAudioData = async () => { throw new Error("unsupported"); };
soundData = new Uint8Array([1]);
assert.equal(await countedSoundHost.audio("playSound", "long.wav", 2), 1);
assert.equal(soundReads, 5, "decode failure also reuses the first provider read");
await countedSoundHost.audio("stopSound", null, null);
countedSoundHost.dispose();
soundData = surroundWav;
const surroundHost = new ProjectHost(countedSoundProvider, () => true);
assert.equal(await surroundHost.audio("playSound", "long.wav", 2), 1);
const surroundContext = TestAudioContext.instances.at(-1);
assert.equal(surroundContext.decodeCalls, 0, "known over-budget surround PCM does not need decoding");
assert.equal(soundReads, 6, "surround fallback reuses the first provider read");
await surroundHost.audio("stopSound", null, null);
surroundContext.sampleRate = 44100;
assert.equal(await surroundHost.audio("playSound", "long.wav", 2), 1);
assert.equal(surroundContext.decodeCalls, 1, "under-budget surround PCM uses continuous playback");
assert.equal(soundReads, 7);
await surroundHost.audio("stopSound", null, null);
soundData = standardSurroundWav;
surroundContext.sampleRate = 48000;
assert.equal(await surroundHost.audio("playSound", "long.wav", 2), 1);
assert.equal(surroundContext.decodeCalls, 1, "over-budget standard surround PCM does not need decoding");
assert.equal(soundReads, 8);
await surroundHost.audio("stopSound", null, null);
surroundHost.dispose();
Object.defineProperty(globalThis, "AudioContext", { configurable: true, value: originalAudioContext });

Object.defineProperty(globalThis, "Audio", {
  configurable: true,
  value: originalAudio,
});
Object.defineProperty(URL, "createObjectURL", {
  configurable: true,
  value: originalCreateObjectUrl,
});
Object.defineProperty(URL, "revokeObjectURL", {
  configurable: true,
  value: originalRevokeObjectUrl,
});

const cancelledSharedGraphicsRead = await (async () => {
  const bytes = pngWithDimensions(1, 1);
  const nativeCreateImageBitmap = globalThis.createImageBitmap;
  const nativeOffscreenCanvas = globalThis.OffscreenCanvas;
  Object.defineProperty(globalThis, "createImageBitmap", {
    configurable: true,
    value: async () => ({ width: 1, height: 1, close() {} }),
  });
  Object.defineProperty(globalThis, "OffscreenCanvas", {
    configurable: true,
    value: testOffscreenCanvas,
  });
  let releaseRead;
  let readStarted;
  const started = new Promise((resolve) => { readStarted = resolve; });
  const readGate = new Promise((resolve) => { releaseRead = resolve; });
  const imageProvider = {
    ...provider,
    identity: "graphics-file-cache-cancel-test",
    async list(path) { return path ? [] : [{ path: "image.png", directory: false }]; },
    async readFile() {
      readStarted();
      await readGate;
      return bytes;
    },
  };
  try {
    const imageHost = new ProjectHost(imageProvider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const caller = new AbortController();
    const first = imageHost.graphics(
      "createFromFile",
      [int(1), string("image.png"), int(1)],
      caller.signal,
    );
    await readStarted;
    const second = imageHost.graphics(
      "createFromFile",
      [int(2), string("image.png"), int(1)],
    );
    const reason = new Error("caller detached");
    caller.abort(reason);
    await assert.rejects(first, (error) => error === reason);
    releaseRead();
    const result = await second;
    imageHost.dispose();
    return result;
  } finally {
    Object.defineProperty(globalThis, "createImageBitmap", {
      configurable: true,
      value: nativeCreateImageBitmap,
    });
    Object.defineProperty(globalThis, "OffscreenCanvas", {
      configurable: true,
      value: nativeOffscreenCanvas,
    });
  }
})();
assert.equal(cancelledSharedGraphicsRead, 1);

const lateGraphicsDecode = await (async () => {
  const bytes = pngWithDimensions(1, 1);
  const imageProvider = {
    ...provider,
    identity: "graphics-file-decode-cancel-test",
    async list(path) { return path ? [] : [{ path: "image.png", directory: false }]; },
    async readFile() { return bytes; },
  };
  const nativeCreateImageBitmap = globalThis.createImageBitmap;
  const nativeOffscreenCanvas = globalThis.OffscreenCanvas;
  let finishDecode;
  let closed = 0;
  Object.defineProperty(globalThis, "createImageBitmap", {
    configurable: true,
    value: () => new Promise((resolve) => {
      finishDecode = () => resolve({
        width: 1,
        height: 1,
        close() { closed += 1; },
      });
    }),
  });
  Object.defineProperty(globalThis, "OffscreenCanvas", {
    configurable: true,
    value: testOffscreenCanvas,
  });
  try {
    const imageHost = new ProjectHost(imageProvider, () => true);
    const int = (value) => ({ type: "int", value });
    const string = (value) => ({ type: "string", value });
    const pending = imageHost.graphics(
      "createFromFile",
      [int(1), string("image.png"), int(1)],
    );
    while (!finishDecode) await new Promise((resolve) => setTimeout(resolve, 0));
    imageHost.dispose();
    finishDecode();
    assert.equal(await pending, 0);
    await new Promise((resolve) => setTimeout(resolve, 0));
    return closed;
  } finally {
    Object.defineProperty(globalThis, "createImageBitmap", {
      configurable: true,
      value: nativeCreateImageBitmap,
    });
    Object.defineProperty(globalThis, "OffscreenCanvas", {
      configurable: true,
      value: nativeOffscreenCanvas,
    });
  }
})();
assert.equal(lateGraphicsDecode, 1);

const missingSpriteHost = new ProjectHost(provider, () => false);
let missingSpriteCache;
const nativeMapSet = Map.prototype.set;
Map.prototype.set = function (key, value) {
  if (
    typeof key === "string" &&
    key.startsWith("__MISSING_SPRITE_") &&
    value instanceof Promise
  ) {
    missingSpriteCache = this;
  }
  return nativeMapSet.call(this, key, value);
};
try {
  for (let index = 0; index < 20_000; index += 1) {
    assert.equal(
      await missingSpriteHost.spriteState(`__missing_sprite_${index}`, "width"),
      0,
    );
  }
} finally {
  Map.prototype.set = nativeMapSet;
}
assert.equal(missingSpriteCache?.size, 0);
missingSpriteHost.dispose();

const tombstoneSets = new Set();
let dynamicSpriteMap;
let dynamicMissCache;
const nativeSetAdd = Set.prototype.add;
Map.prototype.set = function (key, value) {
  if (typeof key === "string" && key.startsWith("__DISPOSED_SPRITE_")) {
    if (value instanceof Promise) dynamicMissCache = this;
    if (value?.kind === "anime") dynamicSpriteMap = this;
  }
  return nativeMapSet.call(this, key, value);
};
Set.prototype.add = function (value) {
  if (
    typeof value === "string" &&
    value.startsWith("__DISPOSED_SPRITE_")
  ) {
    tombstoneSets.add(this);
  }
  return nativeSetAdd.call(this, value);
};
const dynamicStateHost = new ProjectHost(provider, () => false);
const dynamicInt = (value) => ({ type: "int", value });
const dynamicString = (value) => ({ type: "string", value });
try {
  for (let index = 0; index < 20_000; index += 1) {
    const name = `__disposed_sprite_${index}`;
    assert.equal(
      await dynamicStateHost.graphics("spriteAnimeCreate", [
        dynamicString(name),
        dynamicInt(1),
        dynamicInt(1),
      ]),
      1,
    );
    assert.equal(
      await dynamicStateHost.graphics("spriteDispose", [dynamicString(name)]),
      1,
    );
  }
} finally {
  Set.prototype.add = nativeSetAdd;
  Map.prototype.set = nativeMapSet;
}
assert.equal(tombstoneSets.size, 0);
assert.equal(dynamicMissCache?.size, 0);
assert.equal(dynamicSpriteMap?.size, 0);
dynamicStateHost.dispose();

const lifecycleFiles = new Map([
  ["resources/sprites.csv", new TextEncoder().encode("Face,face.png\n")],
  ["resources/face.png", pngWithDimensions(1, 1)],
]);
const lifecycleCreateImageBitmap = globalThis.createImageBitmap;
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: async () => ({ width: 1, height: 1, close() {} }),
});
const lifecycleHost = new ProjectHost({
  ...provider,
  identity: "sprite-lifecycle-test",
  async list(path) {
    if (path === "") return [{ path: "resources", directory: true }];
    if (path === "resources") {
      return [
        { path: "resources/sprites.csv", directory: false },
        { path: "resources/face.png", directory: false },
      ];
    }
    return [];
  },
  async readFile(path) {
    return lifecycleFiles.get(path) ?? null;
  },
}, () => false);
assert.equal(await lifecycleHost.spriteCreated("face"), true);
assert.equal(
  await lifecycleHost.graphics("spriteDispose", [dynamicString("face")]),
  1,
);
assert.equal(await lifecycleHost.spriteCreated("face"), false);
assert.equal(
  await lifecycleHost.graphics("spriteAnimeCreate", [
    dynamicString("face"),
    dynamicInt(1),
    dynamicInt(1),
  ]),
  1,
);
assert.equal(
  await lifecycleHost.graphics("spriteDispose", [dynamicString("face")]),
  1,
);
assert.equal(await lifecycleHost.spriteCreated("face"), false);
assert.equal(
  await lifecycleHost.graphics("spriteDisposeAll", [dynamicInt(0)]),
  -1,
);
assert.equal(await lifecycleHost.spriteCreated("face"), true);
lifecycleHost.dispose();
Object.defineProperty(globalThis, "createImageBitmap", {
  configurable: true,
  value: lifecycleCreateImageBitmap,
});

let graphicsInvalidations = 0;
let imageInvalidations = 0;
const invalidationOffscreenCanvas = globalThis.OffscreenCanvas;
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: testOffscreenCanvas,
});
const invalidationHost = new ProjectHost(provider, () => false);
invalidationHost.setClientBackgroundInvalidator(() => {
  graphicsInvalidations += 1;
});
invalidationHost.setImageInvalidator(() => {
  imageInvalidations += 1;
});
assert.equal(
  await invalidationHost.graphics("create", [
    dynamicInt(1),
    dynamicInt(1),
    dynamicInt(1),
  ]),
  1,
);
assert.equal(graphicsInvalidations, 1);
assert.equal(imageInvalidations, 1);
assert.equal(
  await invalidationHost.graphics("spriteCreate", [
    dynamicString("late"),
    dynamicInt(1),
  ]),
  1,
);
assert.equal(imageInvalidations, 2);
assert.equal(
  await invalidationHost.graphics("cbgSetSprite", [
    dynamicString("late"),
    dynamicInt(0),
    dynamicInt(0),
    dynamicInt(1),
  ]),
  1,
);
assert.equal(graphicsInvalidations, 2);
assert.equal(await invalidationHost.graphics("dispose", [dynamicInt(1)]), 1);
assert.equal(graphicsInvalidations, 3);
assert.equal(imageInvalidations, 3);
assert.equal(
  await invalidationHost.graphics("create", [
    dynamicInt(1),
    dynamicInt(1),
    dynamicInt(1),
  ]),
  1,
);
assert.equal(graphicsInvalidations, 4);
assert.equal(imageInvalidations, 4);
assert.equal(
  await invalidationHost.graphics("spriteAnimeCreate", [
    dynamicString("anime-late"),
    dynamicInt(1),
    dynamicInt(1),
  ]),
  1,
);
assert.equal(
  await invalidationHost.graphics("cbgSetSprite", [
    dynamicString("anime-late"),
    dynamicInt(0),
    dynamicInt(0),
    dynamicInt(1),
  ]),
  1,
);
const beforeAnimeFrame = graphicsInvalidations;
assert.equal(
  await invalidationHost.graphics("spriteAnimeAddFrame", [
    dynamicString("anime-late"),
    dynamicInt(1),
    dynamicInt(0),
    dynamicInt(0),
    dynamicInt(1),
    dynamicInt(1),
    dynamicInt(0),
    dynamicInt(0),
    dynamicInt(1),
  ]),
  1,
);
assert.equal(graphicsInvalidations, beforeAnimeFrame + 1);
invalidationHost.dispose();
Object.defineProperty(globalThis, "OffscreenCanvas", {
  configurable: true,
  value: invalidationOffscreenCanvas,
});

console.log("project host ok");

function testFont(...families) {
  const encoded = families.map((family) => {
    const bytes = new Uint8Array(family.length * 2);
    for (let index = 0; index < family.length; index += 1) {
      bytes[index * 2] = family.charCodeAt(index) >> 8;
      bytes[index * 2 + 1] = family.charCodeAt(index) & 0xff;
    }
    return bytes;
  });
  const stringOffset = 6 + families.length * 12;
  const bytes = new Uint8Array(28 + stringOffset + encoded.reduce((sum, value) => sum + value.length, 0));
  const view = new DataView(bytes.buffer);
  view.setUint32(0, 0x00010000);
  view.setUint16(4, 1);
  bytes.set(new TextEncoder().encode("name"), 12);
  view.setUint32(20, 28);
  view.setUint32(24, bytes.length - 28);
  view.setUint16(30, families.length);
  view.setUint16(32, stringOffset);
  let offset = 0;
  for (const [index, value] of encoded.entries()) {
    const record = 34 + index * 12;
    view.setUint16(record, 3);
    view.setUint16(record + 2, 1);
    view.setUint16(record + 4, index === 1 ? 0x411 : 0x409);
    view.setUint16(record + 6, index === 2 ? 1 : 16);
    view.setUint16(record + 8, value.length);
    view.setUint16(record + 10, offset);
    bytes.set(value, 28 + stringOffset + offset);
    offset += value.length;
  }
  return bytes;
}
