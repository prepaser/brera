import assert from "node:assert/strict";
import { createServer } from "node:http";
import { build } from "esbuild";

const outfile = "build/.tmp/project-scan-config-test.mjs";
await build({
  stdin: {
    contents: 'export { compareDirectoryFileOrder, scanProviderBundle, scanProviderBundleSnapshot } from "./web/runtime/project-scan.ts"; export { HttpFileProvider } from "./web/runtime/provider-http.ts"; export { WebDavFileProvider } from "./web/runtime/provider-webdav.ts"; export { ScopedFileProvider } from "./web/runtime/provider-scoped.ts"; export { LocalFileProvider } from "./web/runtime/provider-local.ts"; export { captureProviderSourceRevision, captureProjectRevision } from "./web/runtime/provider-internals.ts";',
    resolveDir: process.cwd(),
  },
  outfile,
  bundle: true,
  format: "esm",
  platform: "node",
});

const { compareDirectoryFileOrder, scanProviderBundle, scanProviderBundleSnapshot, HttpFileProvider, WebDavFileProvider, ScopedFileProvider, LocalFileProvider, captureProviderSourceRevision, captureProjectRevision } = await import(`../${outfile}?${Date.now()}`);
const encoder = new TextEncoder();
const source = (name) => encoder.encode(`@${name}\nRETURN\n`);

{
  for (const Type of [HttpFileProvider, WebDavFileProvider]) {
    const provider = new Type("https://example.test/%ea%b2%8c%ec%9e%84/");
    assert.equal(provider.relativePath(new URL("https://example.test/%EA%B2%8C%EC%9E%84/ERB/")), "ERB");
    assert.equal(provider.relativePath(new URL("https://example.test/%EA%B2%8C%EC%9E%84x/ERB/")), null);
    assert.equal(provider.relativePath(new URL("https://other.test/%EA%B2%8C%EC%9E%84/ERB/")), null);
    assert.equal(new Type("https://example.test/%47ame/").relativePath(new URL("https://example.test/Game/ERB/")), "ERB");
  }
}

{
  const provider = new WebDavFileProvider("https://example.test/");
  assert.equal(await provider.loadProjectFiles(), null);
  assert.equal(await provider.listProjectFiles(), null);
  let digest = "old";
  provider.captureFileRevision = async (paths) => paths.map((path) => ({ path, digest }));
  const revision = await provider.captureSourceRevision(["ERB/MAIN.ERB"]);
  assert.equal(revision.receipt.kind, "files");
  assert.equal(revision.receipt.files[0].path, "ERB/MAIN.ERB");
  digest = "new";
  assert.notEqual((await provider.captureSourceRevision(["ERB/MAIN.ERB"])).revision, revision.revision);
  const scoped = new ScopedFileProvider(provider, "game");
  assert.equal(await scoped.loadProjectFiles(), null);
  assert.equal(await scoped.listProjectFiles(), null);
  assert.equal((await scoped.captureSourceRevision(["ERB/MAIN.ERB"])).receipt.kind, "files");
}

{
  const files = new Map([
    ["ERB/MAIN.ERB", source("SYSTEM_TITLE")],
    ["ERB/erb", source("SHOULD_NOT_LOAD")],
    ["emuera.config", encoder.encode("SearchSubdirectory:YES\n")],
  ]);
  const calls = new Map();
  const fixture = {
    kind: "webdav", identity: "scan-observations", writable: true,
    capabilities: { list: true, read: true, write: true, delete: true },
    async list(path) {
      calls.set(path, (calls.get(path) ?? 0) + 1);
      if (!path) return [{ path: "ERB", directory: true }, { path: "emuera.config", directory: false }];
      if (path === "ERB") return [...files.keys()].filter((key) => key.startsWith("ERB/")).map((path) => ({ path, directory: false }));
      return [];
    },
    async readFile(path) { calls.set(path, (calls.get(path) ?? 0) + 1); return files.get(path) ?? null; },
    async writeFile() {}, async deleteFile() {},
  };
  const first = await scanProviderBundleSnapshot(fixture);
  assert.deepEqual(first.bundle.sources.map(({ path }) => path), ["ERB/MAIN.ERB"]);
  assert.equal(calls.get(""), 1);
  assert.equal(calls.get("ERB"), 1);
  assert.equal(calls.get("emuera.config"), 1);
  files.set("ERB/OTHER.ERB", source("OTHER"));
  const second = await scanProviderBundleSnapshot(fixture);
  assert.notEqual(first.inventory, second.inventory);
  assert.equal(second.bundle.sources.length, 2);
  const controller = new AbortController();
  const originalList = fixture.list;
  fixture.list = async (path) => {
    const entries = await originalList(path);
    controller.abort();
    return entries;
  };
  await assert.rejects(scanProviderBundleSnapshot(fixture, { signal: controller.signal }), { name: "AbortError" });
  fixture.list = originalList;
  assert.equal((await scanProviderBundleSnapshot(fixture)).bundle.sources.length, 2);
}

assert.deepEqual(["ERB/a/a.erh", "ERB/A/z.erh", "ERB/A.erh"].sort(compareDirectoryFileOrder),
  ["ERB/A.erh", "ERB/A/z.erh", "ERB/a/a.erh"]);

{
  const files = new Map([
    ["MAIN.ERB", source("SYSTEM_TITLE")],
    ["emuera.config", encoder.encode("SearchSubdirectory:YES\n")],
  ]);
  const fixture = (count) => ({
    kind: "http", identity: `directory-limit-${count}`, writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list(path) {
      if (path) return [];
      return [
        ...[...files.keys()].map((name) => ({ path: name, directory: false })),
        ...Array.from({ length: count }, (_, index) => ({ path: `folder${index}`, directory: true })),
      ];
    },
    async readFile(path) { return files.get(path) ?? null; },
  });
  const atLimit = await scanProviderBundleSnapshot(fixture(2048));
  assert.deepEqual(atLimit.bundle.sources.map(({ path }) => path), ["MAIN.ERB"]);
  await assert.rejects(scanProviderBundleSnapshot(fixture(2049)), /provider inventory exceeds directory limit/);
  await assert.rejects(scanProviderBundle(fixture(2049)), /more than 2048 directories/);

  const standard = (count) => ({
    kind: "http", identity: `standard-directory-limit-${count}`, writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list(path) {
      if (!path) return [{ path: "ERB", directory: true }, { path: "debug", directory: true }];
      if (path === "ERB") return [
        { path: "ERB/MAIN.ERB", directory: false },
        ...Array.from({ length: count }, (_, index) => ({ path: `ERB/folder${index}`, directory: true })),
      ];
      if (path === "debug") return [{ path: "debug/debug.config", directory: false }];
      return [];
    },
    async readFile(path) {
      if (path === "ERB/MAIN.ERB") return source("SYSTEM_TITLE");
      if (path === "debug/debug.config") return encoder.encode("");
      return null;
    },
  });
  const standardLimit = await scanProviderBundleSnapshot(standard(2047));
  assert.deepEqual(standardLimit.bundle.sources.map(({ path }) => path), ["ERB/MAIN.ERB"]);
  await assert.rejects(scanProviderBundleSnapshot(standard(2048)), /provider inventory exceeds directory limit/);
}

{
  let feature = false;
  let config = false;
  const server = createServer((request, response) => {
    if (request.url === "/game/.brera-project.json") {
      return response.end(JSON.stringify({ version: 1, files: ["MAIN.ERB", "FEATURE.ERB", "emuera.config"] }));
    }
    if (request.url === "/game/MAIN.ERB") return response.end("@SYSTEM_TITLE\nRETURN\n");
    if (request.url === "/game/FEATURE.ERB" && feature) return response.end("@FEATURE\nRETURN\n");
    if (request.url === "/game/emuera.config" && config) return response.end("SearchSubdirectory:YES\n");
    return response.writeHead(404).end();
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  try {
    const provider = new HttpFileProvider(`http://127.0.0.1:${server.address().port}/game/`);
    await assert.rejects(scanProviderBundleSnapshot(provider, { captureInventory: false }), /Indexed project file is missing:/);
    const paths = ["MAIN.ERB", "FEATURE.ERB", "emuera.config"];
    const before = await provider.captureSourceRevision(paths);
    assert.equal(before.revision, (await provider.captureSourceRevision(paths)).revision);
    feature = true;
    const afterFeature = await provider.captureSourceRevision(paths);
    assert.notEqual(afterFeature.revision, before.revision);
    assert.equal(afterFeature.revision, (await provider.captureSourceRevision(paths)).revision);
    config = true;
    const afterConfig = await provider.captureSourceRevision(paths);
    assert.notEqual(afterConfig.revision, afterFeature.revision);
    const scanned = await scanProviderBundleSnapshot(provider, { captureInventory: false });
    assert.deepEqual(scanned.bundle.sources.map(({ path }) => path), ["MAIN.ERB", "FEATURE.ERB"]);
    feature = false;
    config = false;
    assert.equal((await provider.captureSourceRevision(paths)).revision, before.revision);
  } finally {
    server.closeAllConnections();
    await new Promise((resolve) => server.close(resolve));
  }
}

{
  const contents = new Map([
    ["MAIN.ERB", source("SYSTEM_TITLE")],
    ["CSV/_default.config", encoder.encode("")],
  ]);
  const fixture = {
    kind: "local",
    identity: "literal-config",
    writable: false,
    capabilities: { list: true, read: true, write: false, delete: false },
    async list(path) {
      if (path === "") return [
        { path: "MAIN.ERB", directory: false },
        { path: "CSV", directory: true },
        { path: "CSV\\_default.config", directory: false, literalBackslash: true },
      ];
      if (path === "CSV") return [{ path: "CSV/_default.config", directory: false }];
      return [];
    },
    async readFile(path) { return contents.get(path) ?? null; },
  };
  const bundle = await scanProviderBundle(fixture);
  assert.deepEqual(bundle.sources.map(({ path }) => path), ["MAIN.ERB"]);
  assert.deepEqual(bundle.dataFiles.map(({ path }) => path), ["CSV/_default.config"]);
}

function provider(files) {
  const paths = [...files.keys()];
  return {
    kind: "http",
    capabilities: { list: true, read: true, write: false, delete: false },
    identity: "project-scan-config-test",
    writable: false,
    async list() { return []; },
    async listProjectFiles() { return paths; },
    async readFile(path) { return files.get(path) ?? null; },
  };
}

const files = new Map([
  ["emuera.config", encoder.encode("Search subfolders:YES\n")],
  ["EMUERA.CONFIG", encoder.encode("Search subfolders:NO\n")],
  ["ERB/MAIN.ERB", source("MAIN")],
  ["ERB/deep/DEEP.ERB", source("DEEP")],
  ["CSV/GAMEBASE.CSV", encoder.encode("Code:fixture\n")],
]);
for (const paths of [
  [...files.keys()],
  [...files.keys()].reverse(),
]) {
  const scan = await scanProviderBundle(provider(new Map(paths.map((path) => [path, files.get(path)]))));
  assert.deepEqual(
    scan.sources.map(({ path }) => path).sort(),
    ["ERB/MAIN.ERB", "ERB/deep/DEEP.ERB"],
    "exact canonical config spelling must win over case aliases regardless of listing order",
  );
  assert.deepEqual(
    scan.dataFiles.map(({ path }) => path).sort(),
    ["CSV/GAMEBASE.CSV", "emuera.config"],
    "only the selected runtime config layer belongs in the bundle data files",
  );
}

const packed = provider(new Map(files));
delete packed.listProjectFiles;
packed.loadProjectFiles = async () => [...files].map(([path, data]) => ({ path, data }));
const packedScan = await scanProviderBundle(packed);
assert.deepEqual(packedScan.sources.map(({ path }) => path).sort(), ["ERB/MAIN.ERB", "ERB/deep/DEEP.ERB"]);
assert.deepEqual(packedScan.dataFiles.map(({ path }) => path).sort(), ["CSV/GAMEBASE.CSV", "emuera.config"]);

{
  const indexed = provider(new Map([
    ["emuera.config", encoder.encode("SearchSubdirectory:NO\n")],
    ["ERB/MAIN.ERB", source("MAIN")],
    ["ERB/deep/IGNORED.ERB", null],
  ]));
  assert.deepEqual((await scanProviderBundle(indexed)).sources.map(({ path }) => path), ["ERB/MAIN.ERB"]);
  for (const missing of ["ERB/MISSING.ERB", "CSV/MISSING.CSV", "emuera.config"]) {
    const fixture = provider(new Map([
      ["emuera.config", encoder.encode("SearchSubdirectory:NO\n")],
      ["ERB/MAIN.ERB", source("MAIN")],
      [missing, null],
    ]));
    await assert.rejects(scanProviderBundle(fixture), (error) => error.message === `Indexed project file is missing: ${missing}`);
  }
  const loose = provider(new Map([["MAIN.ERB", source("MAIN")], ["MISSING.ERB", null]]));
  delete loose.listProjectFiles;
  loose.list = async () => [{ path: "MAIN.ERB", directory: false }, { path: "MISSING.ERB", directory: false }];
  assert.deepEqual((await scanProviderBundle(loose)).sources.map(({ path }) => path), ["MAIN.ERB"]);
}

{
  const nested = new Map([
    ["emuera.config", encoder.encode("SearchSubdirectory:YES\n")],
    ["MAIN.ERB", source("MAIN")],
    ["EXTRA/FUNC.ERB", source("FUNC")],
    ["ERB/.git/IGNORED.ERB", source("IGNORED")],
  ]);
  const indexed = provider(nested);
  assert.deepEqual((await scanProviderBundle(indexed)).sources.map(({ path }) => path).sort(), ["EXTRA/FUNC.ERB", "MAIN.ERB"]);
}

for (const standard of [false, true]) {
  const main = standard ? "ERB/MAIN.ERB" : "MAIN.ERB";
  const fixture = provider(new Map([
    ["emuera.config", encoder.encode("SearchSubdirectory:NO\n")],
    [main, source("MAIN")],
  ]));
  delete fixture.listProjectFiles;
  const calls = [];
  fixture.list = async (path) => {
    calls.push(path);
    if (path === "") return [
      { path: "emuera.config", directory: false },
      { path: "notes", directory: true },
      ...(standard ? [{ path: "ERB", directory: true }, { path: "EMUERA.CONFIG", directory: true }] : [{ path: main, directory: false }]),
    ];
    if (path === "ERB") return [{ path: main, directory: false }];
    throw new Error(`unexpected directory listing: ${path}`);
  };
  assert.deepEqual((await scanProviderBundle(fixture)).sources.map(({ path }) => path), [main]);
  assert.ok(!calls.includes("notes") && !calls.includes("EMUERA.CONFIG"));
}

{
  const config = encoder.encode("Debug window width:1234\n");
  const fixture = provider(new Map([["MAIN.ERB", source("MAIN")], ["debug/debug.config", config]]));
  delete fixture.listProjectFiles;
  fixture.list = async (path) => {
    if (path === "") return [{ path: "MAIN.ERB", directory: false }, { path: "debug", directory: true }];
    if (path === "debug") return [{ path: "debug/debug.config", directory: false }, { path: "debug/nested", directory: true }];
    throw new Error(`unexpected directory listing: ${path}`);
  };
  const first = await scanProviderBundleSnapshot(fixture);
  assert.deepEqual(first.bundle.dataFiles.map(({ path }) => path), ["debug/debug.config"]);
  fixture.list = async (path) => {
    if (path === "") return [{ path: "MAIN.ERB", directory: false }, { path: "debug", directory: true }];
    if (path === "debug") return [];
    throw new Error(`unexpected directory listing: ${path}`);
  };
  const second = await scanProviderBundleSnapshot(fixture);
  assert.notEqual(first.inventory, second.inventory);
}

const unrepresentable = provider(new Map([
  ["MAIN.ERB", source("MAIN")],
  ["ERB\\ROOT.ERB", source("ROOT")],
]));
delete unrepresentable.listProjectFiles;
unrepresentable.list = async () => [
  { path: "MAIN.ERB", directory: false },
  { path: "ERB\\ROOT.ERB", directory: false, literalBackslash: true },
];
await assert.rejects(scanProviderBundle(unrepresentable), /filename contains a backslash.*Rename/);
const separatorProvider = provider(new Map([
  ["MAIN.ERB", source("MAIN")],
  ["ERB\\ROOT.ERB", source("ROOT")],
]));
assert.ok((await scanProviderBundle(separatorProvider)).sources.some(({ path }) => path === "ERB\\ROOT.ERB"));
const unrelatedBackslash = provider(new Map([
  ["MAIN.ERB", source("MAIN")],
  ["notes\\info.txt", encoder.encode("unrelated")],
]));
assert.deepEqual((await scanProviderBundle(unrelatedBackslash)).sources.map(({ path }) => path), ["MAIN.ERB"]);

function backslashDirectoryProvider({ recursive, standard = false, nested = false }) {
  const files = new Map([
    [standard ? "ERB/MAIN.ERB" : "MAIN.ERB", source("MAIN")],
    ["emuera.config", encoder.encode(`SearchSubdirectory:${recursive ? "YES" : "NO"}\n`)],
  ]);
  const fixture = provider(files);
  delete fixture.listProjectFiles;
  const invalid = {
    path: `${nested ? "ERB/" : ""}EXTRA\\STUFF`,
    directory: true,
    literalBackslash: true,
  };
  fixture.list = async (path) => {
    if (path === "") return [
      { path: "emuera.config", directory: false },
      standard ? { path: "ERB", directory: true } : { path: "MAIN.ERB", directory: false },
      ...(!nested ? [invalid] : []),
    ];
    if (path === "ERB") return [
      { path: "ERB/MAIN.ERB", directory: false },
      ...(nested ? [invalid] : []),
    ];
    throw new Error(`unexpected directory listing: ${path}`);
  };
  return fixture;
}
await assert.rejects(
  scanProviderBundle(backslashDirectoryProvider({ recursive: true })),
  /directory name contains a backslash.*Rename/,
);
assert.equal((await scanProviderBundle(backslashDirectoryProvider({ recursive: false }))).sources.length, 1);
assert.equal((await scanProviderBundle(backslashDirectoryProvider({ recursive: true, standard: true }))).sources.length, 1);
await assert.rejects(
  scanProviderBundle(backslashDirectoryProvider({ recursive: false, standard: true, nested: true })),
  /directory name contains a backslash.*Rename/,
);

{
  const fixture = provider(new Map([["ERB/MAIN.ERB", source("MAIN")]]));
  delete fixture.listProjectFiles;
  let extra = [{ path: "notes%FF", directory: true, invalidUtf8: true }];
  fixture.list = async (path) => {
    if (!path) return [{ path: "ERB", directory: true }, { path: "debug", directory: true }, ...extra];
    if (path === "ERB") return [{ path: "ERB/MAIN.ERB", directory: false }];
    if (path === "debug") return [{ path: "debug/notes%FF.ERB", directory: false, invalidUtf8: true }];
    return [];
  };
  assert.deepEqual((await scanProviderBundle(fixture)).sources.map(({ path }) => path), ["ERB/MAIN.ERB"]);
  extra = [{ path: "bad%FF.ERB", directory: false, invalidUtf8: true }];
  await assert.rejects(scanProviderBundle(fixture), /not valid UTF-8.*Rename/);
  extra = [];
  fixture.list = async (path) => !path ? [{ path: "ERB", directory: true }] : [{ path: "ERB/bad%FF", directory: true, invalidUtf8: true }];
  await assert.rejects(scanProviderBundle(fixture), /not valid UTF-8.*Rename/);
}

const nestedExcluded = new Map([
  ["emuera.config", encoder.encode("Search subfolders:YES\n")],
  ["ERB/MAIN.ERB", source("MAIN")],
  ["ERB/node_modules/DEMO.ERB", source("DEMO")],
  ["ERB/deep/VALID.ERB", source("VALID")],
]);
for (const fixture of [provider(nestedExcluded), packedPolicyProvider(nestedExcluded)]) {
  const scan = await scanProviderBundle(fixture);
  assert.deepEqual(scan.sources.map(({ path }) => path).sort(), ["ERB/MAIN.ERB", "ERB/deep/VALID.ERB"]);
}

{
  const files = new Map([
    ["emuera.config", encoder.encode("SearchSubdirectory:YES\n")],
    ["MAIN.ERB", source("MAIN")],
    ["nested/extensions/KEEP.ERB", source("KEEP")],
    ["ExTeNsIoNs/mod/ERB/PATCH.ERB", source("PATCH")],
    ["ExTeNsIoNs/mod/CSV/extra.csv", encoder.encode("ignored")],
  ]);
  const indexed = provider(files);
  const packed = packedPolicyProvider(files);
  const loose = provider(files);
  delete loose.listProjectFiles;
  const listed = [];
  const tree = new Map([
    ["", [{ path: "emuera.config", directory: false }, { path: "MAIN.ERB", directory: false }, { path: "nested", directory: true }, { path: "ExTeNsIoNs", directory: true }]],
    ["nested", [{ path: "nested/extensions", directory: true }]],
    ["nested/extensions", [{ path: "nested/extensions/KEEP.ERB", directory: false }]],
  ]);
  loose.list = async (path) => {
    listed.push(path);
    if (path.startsWith("ExTeNsIoNs")) throw new Error("project extensions were scanned as base sources");
    return tree.get(path) ?? [];
  };
  for (const fixture of [indexed, packed, loose]) {
    const scan = await scanProviderBundleSnapshot(fixture);
    assert.deepEqual(scan.bundle.sources.map(({ path }) => path).sort(), ["MAIN.ERB", "nested/extensions/KEEP.ERB"]);
    assert.deepEqual(scan.bundle.dataFiles.map(({ path }) => path), ["emuera.config"]);
  }
  assert.ok(!listed.some((path) => path.startsWith("ExTeNsIoNs")));
}

const orderedFiles = new Map([
  ["ROOT.ERB", source("ROOT")],
  ["CSV/default.config", encoder.encode("Search subfolders:YES\nSort filenames:NO\n")],
  ["CSV/fixed.config", encoder.encode("Ignore case:NO\n")],
  ["ERB/deep/child/C.ERB", source("C")],
  ["ERB/deep/B.ERB", source("B")],
  ["ERB/A.ERB", source("A")],
]);
const orderedWalk = provider(orderedFiles);
delete orderedWalk.listProjectFiles;
const orderedTree = new Map([
  ["", [{ path: "CSV", directory: true }, { path: "ERB", directory: true }, { path: "ROOT.ERB", directory: false }]],
  ["CSV", [{ path: "CSV/default.config", directory: false }, { path: "CSV/fixed.config", directory: false }]],
  ["ERB", [{ path: "ERB/A.ERB", directory: false }, { path: "ERB/deep", directory: true }]],
  ["ERB/deep", [{ path: "ERB/deep/B.ERB", directory: false }, { path: "ERB/deep/child", directory: true }]],
  ["ERB/deep/child", [{ path: "ERB/deep/child/C.ERB", directory: false }]],
]);
orderedWalk.list = async (path) => orderedTree.get(path) ?? [];
const orderedPack = provider(orderedFiles);
delete orderedPack.listProjectFiles;
orderedPack.loadProjectFiles = async () => [...orderedFiles].map(([path, data]) => ({ path, data }));
const expectedOrder = ["ROOT.ERB", "ERB/deep/child/C.ERB", "ERB/deep/B.ERB", "ERB/A.ERB"];
for (const fixture of [orderedWalk, provider(orderedFiles), orderedPack]) {
  const scan = await scanProviderBundle(fixture);
  assert.deepEqual(scan.sources.map(({ path }) => path), expectedOrder);
  assert.deepEqual(scan.dataFiles.map(({ path }) => path).sort(), ["CSV/default.config", "CSV/fixed.config"]);
}
const manualOrder = new Map([...orderedFiles].reverse());
for (const fixture of [provider(manualOrder), packedPolicyProvider(manualOrder)]) {
  const scan = await scanProviderBundle(fixture);
  assert.deepEqual(scan.sources.map(({ path }) => path), [...expectedOrder].reverse(), "explicit artifact order must remain intact");
}

const ordinalFiles = new Map([
  ["emuera.config", encoder.encode("Search subfolders:YES\nSort filenames:NO\n")],
  ["Z.ERB", source("Z")],
  ["A.ERB", source("A")],
  ["ERB/\uE000.ERB", source("BMP")],
  ["ERB/\u{10000}.ERB", source("SUPPLEMENTARY")],
]);
const ordinalWalk = provider(ordinalFiles);
delete ordinalWalk.listProjectFiles;
ordinalWalk.list = async (path) => ({
  "": [
    { path: "Z.ERB", directory: false },
    { path: "ERB", directory: true },
    { path: "emuera.config", directory: false },
    { path: "A.ERB", directory: false },
  ],
  ERB: [
    { path: "ERB/\uE000.ERB", directory: false },
    { path: "ERB/\u{10000}.ERB", directory: false },
  ],
}[path] ?? []);
assert.deepEqual(
  (await scanProviderBundle(ordinalWalk)).sources.map(({ path }) => path),
  ["A.ERB", "Z.ERB", "ERB/\u{10000}.ERB", "ERB/\uE000.ERB"],
  "loose discovery must use UTF-16 ordinal order regardless of provider enumeration order",
);
for (const fixture of [provider(ordinalFiles), packedPolicyProvider(ordinalFiles)]) {
  assert.deepEqual(
    (await scanProviderBundle(fixture)).sources.map(({ path }) => path),
    ["Z.ERB", "A.ERB", "ERB/\uE000.ERB", "ERB/\u{10000}.ERB"],
    "explicit index and pack order must remain intact",
  );
}
const fallbackFiles = new Map([...ordinalFiles].map(([path, data]) => [path.replace(/^ERB\//, "nested/"), data]));
const fallbackWalk = provider(fallbackFiles);
delete fallbackWalk.listProjectFiles;
fallbackWalk.list = async (path) => (await ordinalWalk.list(path === "nested" ? "ERB" : path))
  .map((entry) => ({ ...entry, path: entry.path.replace(/^ERB(?=\/|$)/, "nested") }));
assert.deepEqual(
  (await scanProviderBundle(fallbackWalk)).sources.map(({ path }) => path),
  ["A.ERB", "Z.ERB", "nested/\u{10000}.ERB", "nested/\uE000.ERB"],
);

const walkTree = new Map([
  ["", [
    { path: "emuera.config", directory: false },
    { path: "EMUERA.CONFIG", directory: false },
    { path: "ERB", directory: true },
    { path: "CSV", directory: true },
  ]],
  ["ERB", [
    { path: "ERB/MAIN.ERB", directory: false },
    { path: "ERB/deep", directory: true },
  ]],
  ["ERB/deep", [{ path: "ERB/deep/DEEP.ERB", directory: false }]],
  ["CSV", [{ path: "CSV/GAMEBASE.CSV", directory: false }]],
]);
const walked = provider(new Map(files));
delete walked.listProjectFiles;
walked.list = async (path) => walkTree.get(path) ?? [];
const walkedScan = await scanProviderBundle(walked);
assert.deepEqual(walkedScan.sources.map(({ path }) => path).sort(), ["ERB/MAIN.ERB", "ERB/deep/DEEP.ERB"]);
assert.deepEqual(walkedScan.dataFiles.map(({ path }) => path).sort(), ["CSV/GAMEBASE.CSV", "emuera.config"]);

const sortedTree = new Map([
  ["", [
    { path: "emuera.config", directory: false },
    { path: "ERB", directory: true },
  ]],
  ["ERB", [
    { path: "ERB/deep", directory: true },
    { path: "ERB/Z.ERB", directory: false },
    { path: "ERB/A.ERB", directory: false },
  ]],
  ["ERB/deep", [{ path: "ERB/deep/B.ERB", directory: false }]],
]);
const sortedFiles = new Map([
  ["emuera.config", encoder.encode("Search subfolders:YES\nSort filenames:YES\n")],
  ["ERB/Z.ERB", source("Z")],
  ["ERB/A.ERB", source("A")],
  ["ERB/deep/B.ERB", source("B")],
]);
const sorted = provider(sortedFiles);
delete sorted.listProjectFiles;
sorted.list = async (path) => sortedTree.get(path) ?? [];
const sortedScan = await scanProviderBundle(sorted);
assert.deepEqual(
  sortedScan.sources.map(({ path }) => path),
  ["ERB/A.ERB", "ERB/Z.ERB", "ERB/deep/B.ERB"],
  "filename sorting must process direct files before recursive subdirectories",
);

function policyFixture(value) {
  return new Map([
    ["emuera.config", encoder.encode(`Search subfolders:${value}\nSort filenames:${value}\n`)],
    ["ERB/MAIN.ERB", source("MAIN")],
    ["ERB/deep/DEEP.ERB", source("DEEP")],
    ["CSV/GAMEBASE.CSV", encoder.encode("Code:fixture\n")],
    ["CSV/deep/ABL.csv", encoder.encode("Code:nested\n")],
  ]);
}

function indexedPolicyProvider(files) {
  return provider(files);
}

function packedPolicyProvider(files) {
  const fixture = provider(files);
  delete fixture.listProjectFiles;
  fixture.loadProjectFiles = async () => [...files].map(([path, data]) => ({ path, data }));
  return fixture;
}

function walkedPolicyProvider(files) {
  const fixture = provider(files);
  delete fixture.listProjectFiles;
  const tree = new Map([
    ["", [
      { path: "emuera.config", directory: false },
      { path: "ERB", directory: true },
      { path: "CSV", directory: true },
    ]],
    ["ERB", [
      { path: "ERB/MAIN.ERB", directory: false },
      { path: "ERB/deep", directory: true },
    ]],
    ["ERB/deep", [{ path: "ERB/deep/DEEP.ERB", directory: false }]],
    ["CSV", [
      { path: "CSV/GAMEBASE.CSV", directory: false },
      { path: "CSV/deep", directory: true },
    ]],
    ["CSV/deep", [{ path: "CSV/deep/ABL.csv", directory: false }]],
  ]);
  fixture.list = async (path) => tree.get(path) ?? [];
  return fixture;
}

for (const [name, makeProvider] of [
  ["indexed", indexedPolicyProvider],
  ["packed", packedPolicyProvider],
  ["walked", walkedPolicyProvider],
]) {
  for (const value of ["YES", "\u0085YES\u0085", "2147483647", "-2147483648"]) {
    const scan = await scanProviderBundle(makeProvider(policyFixture(value)));
    assert.deepEqual(
      scan.sources.map(({ path }) => path).sort(),
      ["ERB/MAIN.ERB", "ERB/deep/DEEP.ERB"],
      `${name} scan must accept signed-Int32 true values and Rust whitespace`,
    );
    assert.deepEqual(
      scan.dataFiles.map(({ path }) => path).sort(),
      ["CSV/GAMEBASE.CSV", "CSV/deep/ABL.csv", "emuera.config"],
      `${name} scan must recurse data files for accepted policy values`,
    );
  }
  for (const value of ["NO", "0", "2147483648", "-2147483649", "\uFEFFYES\uFEFF", "YES\uFEFF"]) {
    const scan = await scanProviderBundle(makeProvider(policyFixture(value)));
    assert.deepEqual(
      scan.sources.map(({ path }) => path).sort(),
      ["ERB/MAIN.ERB"],
      `${name} scan must reject false, out-of-range, and FEFF-padded values`,
    );
    assert.deepEqual(
      scan.dataFiles.map(({ path }) => path).sort(),
      ["CSV/GAMEBASE.CSV", "emuera.config"],
      `${name} scan must retain direct data files for non-recursive policy`,
    );
  }

  const trailingFeffKey = policyFixture("YES");
  trailingFeffKey.set(
    "emuera.config",
    encoder.encode("Search subfolders\uFEFF:YES\nSort filenames:NO\n"),
  );
  const feffKeyScan = await scanProviderBundle(makeProvider(trailingFeffKey));
  assert.deepEqual(
    feffKeyScan.sources.map(({ path }) => path).sort(),
    ["ERB/MAIN.ERB"],
    `${name} scan must not trim FEFF from a config key`,
  );

  const repeatedFeff = policyFixture("NO");
  repeatedFeff.set("emuera.config", encoder.encode("; config\n\uFEFF\uFEFFSearch subfolders:YES\n"));
  assert.deepEqual(
    (await scanProviderBundle(makeProvider(repeatedFeff))).sources.map(({ path }) => path).sort(),
    ["ERB/MAIN.ERB", "ERB/deep/DEEP.ERB"],
  );
  const nonAsciiBoolean = policyFixture("YEſ");
  assert.deepEqual(
    (await scanProviderBundle(makeProvider(nonAsciiBoolean))).sources.map(({ path }) => path).sort(),
    ["ERB/MAIN.ERB"],
  );

  const nelKey = policyFixture("NO");
  nelKey.set(
    "emuera.config",
    encoder.encode("Search subfolders\u0085:YES\u0085\nSort filenames:NO\n"),
  );
  const nelKeyScan = await scanProviderBundle(makeProvider(nelKey));
  assert.deepEqual(
    nelKeyScan.sources.map(({ path }) => path).sort(),
    ["ERB/MAIN.ERB", "ERB/deep/DEEP.ERB"],
    `${name} scan must trim NEL around a config key and value`,
  );
}

const aliasTree = new Map([
  ["", [
    { path: "cSv", directory: true },
    { path: "csv", directory: true },
  ]],
  ["cSv", [{ path: "cSv/_default.config", directory: false }]],
  ["csv", [{ path: "csv/_default.config", directory: false }]],
]);
const aliasFiles = new Map([
  ["cSv/_default.config", encoder.encode("Search subfolders:NO\n")],
  ["csv/_default.config", encoder.encode("Search subfolders:YES\n")],
]);
const aliases = provider(aliasFiles);
delete aliases.listProjectFiles;
aliases.list = async (path) => aliasTree.get(path) ?? [];
const aliasScan = await scanProviderBundle(aliases);
assert.equal(
  aliasScan.dataFiles.some(({ path }) => path === "csv/_default.config"),
  true,
  "canonical runtime config directory spelling must win over a case alias",
);

const ambiguousDirectoryTree = new Map([
  ["", [
    { path: "CSV", directory: true },
    { path: "cSv", directory: true },
  ]],
  ["CSV", [{ path: "CSV/_default.config", directory: false }]],
  ["cSv", [{ path: "cSv/_default.config", directory: false }]],
]);
const ambiguousDirectories = provider(new Map([
  ["CSV/_default.config", encoder.encode("Search subfolders:YES\n")],
  ["cSv/_default.config", encoder.encode("Search subfolders:NO\n")],
]));
delete ambiguousDirectories.listProjectFiles;
ambiguousDirectories.list = async (path) => ambiguousDirectoryTree.get(path) ?? [];
await assert.rejects(
  () => scanProviderBundle(ambiguousDirectories),
  /runtime config path csv\/_default\.config has ambiguous case-insensitive matches/,
  "ambiguous configuration paths are rejected regardless of the provider's directory spelling",
);

const splitCase = new Map([
  ["emuera.config", encoder.encode("Search subfolders:NO\n")],
  ["CSV/_fixed.config", encoder.encode("Search subfolders:YES\n")],
  ["csv/ABL.csv", encoder.encode("0,Strength\n")],
  ["ERB/deep/DEEP.ERB", source("DEEP")],
]);
const splitTree = new Map([
  ["", [
    { path: "emuera.config", directory: false },
    { path: "csv", directory: true },
    { path: "CSV", directory: true },
    { path: "ERB", directory: true },
  ]],
  ["csv", [{ path: "csv/ABL.csv", directory: false }]],
  ["CSV", [{ path: "CSV/_fixed.config", directory: false }]],
  ["ERB", [{ path: "ERB/deep", directory: true }]],
  ["ERB/deep", [{ path: "ERB/deep/DEEP.ERB", directory: false }]],
]);
const splitLoose = provider(splitCase);
delete splitLoose.listProjectFiles;
splitLoose.list = async path => splitTree.get(path) ?? [];
const splitPacked = packedPolicyProvider(splitCase);
splitPacked.scanReceipt = () => ({ kind: "artifact", path: ".brera-project.msgpack", origin: "fixture", digest: "packed-content" });
splitPacked.list = async () => { throw new Error("source pack attempted a directory listing"); };
const splitIndexed = provider(splitCase);
splitIndexed.scanReceipt = () => ({ kind: "artifact", path: ".brera-project.json", origin: "fixture", digest: "indexed-content" });
splitIndexed.list = async () => { throw new Error("source index attempted a directory listing"); };
for (const fixture of [splitLoose, splitIndexed, splitPacked]) {
  const { bundle } = await scanProviderBundleSnapshot(fixture);
  assert.deepEqual(bundle.sources.map(({ path }) => path), ["ERB/deep/DEEP.ERB"]);
}

const ambiguous = new Map([
  ["EMUERA.CONFIG", encoder.encode("Search subfolders:YES\n")],
  ["Emuera.Config", encoder.encode("Search subfolders:NO\n")],
  ["ERB/MAIN.ERB", source("MAIN")],
]);
for (const paths of [[...ambiguous.keys()], [...ambiguous.keys()].reverse()]) {
  await assert.rejects(
    () => scanProviderBundle(provider(new Map(paths.map((path) => [path, ambiguous.get(path)])))),
    /ambiguous case-insensitive matches/,
    "ambiguous config aliases must not use provider listing order",
  );
}

{
  const calls = { directories: 0, files: 0 };
  const file = (name, text) => ({
    kind: "file",
    name,
    async getFile() { return new File([text], name); },
  });
  const directory = (name, entries = {}) => ({
    kind: "directory",
    name,
    children: new Map(Object.entries(entries)),
    async *entries() { yield* this.children; },
    async getDirectoryHandle(child) {
      calls.directories++;
      const handle = this.children.get(child);
      if (handle?.kind !== "directory") throw new DOMException("missing", "NotFoundError");
      return handle;
    },
    async getFileHandle(child) {
      calls.files++;
      const handle = this.children.get(child);
      if (handle?.kind !== "file") throw new DOMException("missing", "NotFoundError");
      return handle;
    },
  });
  const deep = directory("deep", { "MAIN.ERB": file("MAIN.ERB", "@OLD\nRETURN\n") });
  const erb = directory("ERB", { nested: directory("nested", { deep }) });
  const root = directory("fixture", {
    "emuera.config": file("emuera.config", "SearchSubdirectory:YES\n"),
    ERB: erb,
  });
  const local = new LocalFileProvider(root);
  const progress = [];
  const first = await scanProviderBundleSnapshot(local, { onProgress: event => progress.push(event) });
  assert.ok(progress.some(p => p.stage === "list" && p.completedDirectories === 0 && p.discoveredEntries > 0 && p.pending > 0));
  assert.equal(progress.at(-1).completedDirectories, 4);
  assert.equal(progress.at(-1).discoveredEntries, 5);
  assert.equal(progress.at(-1).pending, 0);
  assert.deepEqual(first.bundle.sources.map(({ path, text }) => [path, text]), [["ERB/nested/deep/MAIN.ERB", "@OLD\nRETURN\n"]]);
  assert.ok(calls.directories <= 1, `source scan repeated directory lookups: ${calls.directories}`);
  assert.ok(calls.files <= 1, `source scan repeated file lookups: ${calls.files}`);

  calls.directories = 0;
  calls.files = 0;
  const revision = await captureProjectRevision(local, ["ERB/nested/deep/MAIN.ERB"]);
  assert.equal(calls.directories, 0);
  assert.equal(calls.files, 0);
  assert.equal(revision.source.receipt.files[0].path, "ERB/nested/deep/MAIN.ERB");

  const before = await captureProviderSourceRevision(local, ["ERB/nested/deep/MAIN.ERB"]);
  erb.children.set("nested", directory("nested", {
    deep: directory("deep", { "MAIN.ERB": file("MAIN.ERB", "@NEW\nRETURN\n") }),
  }));
  const changed = await captureProviderSourceRevision(local, ["ERB/nested/deep/MAIN.ERB"]);
  assert.notEqual(changed.revision, before.revision, "fresh revision must see replaced directories");
  assert.notEqual((await captureProjectRevision(local, ["ERB/nested/deep/MAIN.ERB"])).source.revision, revision.source.revision);
  const second = await scanProviderBundleSnapshot(local);
  assert.equal(second.bundle.sources[0].text, "@NEW\nRETURN\n");
  erb.children.delete("nested");
  const removed = await captureProviderSourceRevision(local, ["ERB/nested/deep/MAIN.ERB"]);
  assert.notEqual(removed.revision, changed.revision, "fresh revision must see removed directories");
  assert.equal((await scanProviderBundleSnapshot(local)).bundle.sources.length, 0);

  const texts = ["", "a", "한글", "🙂", "x".repeat(131073), "ab", "日本語", "c", "def", "last"];
  const entries = texts.map((text, i) => [`M${i}.ERB`, file(`M${i}.ERB`, text)]);
  const mixed = new LocalFileProvider(directory("mixed", Object.fromEntries(entries)));
  const reads = [];
  const { bundle } = await scanProviderBundleSnapshot(mixed, {
    onProgress: event => { if (event.stage === "read") reads.push(event); },
  });
  assert.deepEqual(bundle.sources.map(({ path, text }) => [path, text]), texts.map((text, i) => [`M${i}.ERB`, text]));
  assert.equal(reads[0].discoveredFiles, texts.length);
  assert.equal(reads.at(-1).completedFiles, texts.length);

  const held = Promise.withResolvers();
  const slow = new LocalFileProvider(directory("slow", {
    "ONE.ERB": file("ONE.ERB", "one"),
    "TWO.ERB": { kind: "file", getFile: () => held.promise },
  })).createScanBatch();
  const clock = globalThis.performance;
  let now = 0;
  try {
    globalThis.performance = { now: () => now };
    const first = slow.readFile("ONE.ERB");
    const second = slow.readFile("TWO.ERB");
    now += 500;
    assert.deepEqual(await first, encoder.encode("one"), "a slow open must not wait for the rest of the group");
    held.resolve(new File(["two"], "TWO.ERB"));
    assert.deepEqual(await second, encoder.encode("two"));
  } finally {
    globalThis.performance = clock;
  }
}

console.log("project scan config aliases ok");
