import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/source-patch-test.mjs";
await build({
  entryPoints: ["web/runtime/extension.ts"],
  outfile,
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
});

const {
  applyExtension,
  applyExtensionSources,
  applyExtensions,
  applyExtensionsSources,
  applySourcePatches,
  extensionCollectionEntries,
  discoverExtensionPackages,
  discoverEnabledManifests,
  extensionTargetValues,
  extensionTargetsMatch,
  extractSourcePatchDirectives,
  loadExtension,
  loadExtensionSelection,
  loadExtensionSources,
  parseExtensionManifest,
  parseSourcePatchDirectives,
} = await import(`${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`);

assert.throws(
  () => parseExtensionManifest('{"apiVersion":2,"id":"old"}'),
  /unsupported; expected 1/,
);
assert.equal(parseExtensionManifest('{"apiVersion":1,"id":"test"}').id, "test");
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":7}'),
  /id must be a string/,
);
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":"test","name":7}'),
  /name must be a string/,
);
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":"test","enabled":"false"}'),
  /enabled must be a boolean/,
);
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":"../test"}'),
  /path separators/,
);
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":"test\\u0000id"}'),
  /control characters/,
);
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":"test","name":"bad\\nname"}'),
  /control characters/,
);
for (const field of ["id", "name", "targets"]) {
  const manifest = field === "targets"
    ? `{"apiVersion":1,"id":"test","targets":["bad\\uD800"]}`
    : field === "id"
      ? '{"apiVersion":1,"id":"bad\\uD800"}'
      : `{"apiVersion":1,"id":"test","${field}":"bad\\uD800"}`;
  assert.throws(
    () => parseExtensionManifest(manifest),
    /well-formed Unicode/,
  );
}
assert.deepEqual(
  parseExtensionManifest(
    '{"id":"off","enabled":false,"apiVersion":"broken","name":7,"targets":null,"priority":1.5}',
  ),
  {
    apiVersion: 1,
    id: "off",
    name: "off",
    targets: ["*"],
    priority: 100,
    enabled: false,
  },
);
assert.throws(
  () => parseExtensionManifest('{"enabled":false}'),
  /id must be a string/,
);
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":"test","priority":1.5}'),
  /signed 32-bit integer/,
);
assert.throws(
  () => parseExtensionManifest('{"apiVersion":1,"id":"test","priority":3000000000}'),
  /signed 32-bit integer/,
);

const targetProject = {
  profile: "emuEe",
  sources: [],
  dataFiles: [
    {
      path: "CSV/GAMEBASE.CSV",
      text: "コード,41,ignored\nタイトル,First target,ignored\nコード,invalid\n",
    },
    {
      path: "csv/gamebase.csv",
      text: "コード,invalid\n",
    },
  ],
};
assert.deepEqual(extensionTargetValues(targetProject, "fixture-folder"), [
  "0",
  "fixture-folder",
]);
const firstColumnTargetProject = {
  profile: "emuEe",
  sources: [],
  dataFiles: [{
    path: "CSV/GAMEBASE.CSV",
    text: "コード,00042suffix,ignored\nタイトル,Final target,ignored\n",
  }],
};
assert.deepEqual(extensionTargetValues(firstColumnTargetProject, ""), ["42", "Final target"]);
assert.equal(
  extensionTargetsMatch({ targets: ["0"] }, targetProject, "fixture-folder"),
  true,
);
assert.equal(
  extensionTargetsMatch({ targets: ["final target"] }, firstColumnTargetProject, ""),
  true,
);
assert.equal(
  extensionTargetsMatch({ targets: ["fixture-folder"] }, targetProject, "fixture-folder"),
  true,
);
assert.equal(extensionTargetsMatch({ targets: ["*"] }, targetProject, ""), true);
assert.equal(extensionTargetsMatch({ targets: ["other"] }, targetProject, "fixture-folder"), false);

const highLayerTargetProject = {
  profile: "emuEe",
  sources: [],
  dataFiles: [
    { path: "CSV/Z/GAMEBASE.CSV", text: "コード,1\nタイトル,Project\n", layer: 0 },
    { path: "CSV/A/GAMEBASE.CSV", text: "コード,2\nタイトル,Extension\n", layer: 100 },
  ],
};
assert.deepEqual(extensionTargetValues(highLayerTargetProject, ""), ["2", "Extension"]);
assert.equal(extensionTargetsMatch({ targets: ["extension"] }, highLayerTargetProject, ""), true);
assert.equal(extensionTargetsMatch({ targets: ["project"] }, highLayerTargetProject, ""), false);
const lowLayerTargetProject = {
  profile: "emuEe",
  sources: [],
  dataFiles: [
    { path: "CSV/A/GAMEBASE.CSV", text: "コード,1\nタイトル,Project\n", layer: 0 },
    { path: "CSV/Z/GAMEBASE.CSV", text: "コード,2\nタイトル,Extension\n", layer: -100 },
  ],
};
assert.deepEqual(extensionTargetValues(lowLayerTargetProject, ""), ["1", "Project"]);
assert.equal(extensionTargetsMatch({ targets: ["project"] }, lowLayerTargetProject, ""), true);
assert.equal(extensionTargetsMatch({ targets: ["extension"] }, lowLayerTargetProject, ""), false);

const directives = parseSourcePatchDirectives(`
PATCH("apple", "banana")
PATCHWITHFILENAME("TARGET\\\\.ERB$", "red", "blue", "gi")
PATCHBYFILENAME("FULL\\\\.ERB$", "@FULL\\nPRINTL replaced\\n")
`);
assert.deepEqual(
  parseSourcePatchDirectives([
    'PATCH("x", "y", "i")',
    'PATCH("x", "z", "")',
  ].join("\n")).map(({ flags }) => flags),
  ["i", ""],
);
const commentedPatches = extractSourcePatchDirectives([
  'PATCH("apple;fruit", "banana;fruit") ; description',
  'PATCHWITHFILENAME("TARGET\\\\.ERB$", "red", "blue", "gi") ; description',
  'PATCHBYFILENAME("FULL\\\\.ERB$", "@FULL\\nPRINTL replaced; text\\n") ; description',
].join("\n"));
assert.deepEqual(commentedPatches.directives, [
  { type: "patch", pattern: "apple;fruit", replacement: "banana;fruit", flags: "g" },
  directives[1],
  { type: "patchByFilename", filename: "FULL\\.ERB$", source: "@FULL\nPRINTL replaced; text\n" },
]);
assert.equal(commentedPatches.source, "\n\n");
const crlfPatch = applyExtension({
  profile: "emuEe",
  sources: [{ path: "MAIN.ERB", text: "@SYSTEM_TITLE\r\nPRINTL TARGET\r\nRETURN\r\n", layer: 0 }],
}, {
  provider: { identity: "crlf", writable: false },
  manifest: { apiVersion: 1, id: "crlf", name: "crlf", targets: ["*"], priority: 100, enabled: true },
  packagePath: "",
  rawSources: [{ path: "EXT.ERB", text: 'PATCH("TARGET\\r\\nRETURN","CHANGED")\r\n@EXT\r\nPRINTL TARGET\r\nRETURN\r\n', layer: 0 }],
  bundle: { profile: "emuEe", sources: [], dataFiles: [] },
  overlay: { raw: [], memory: [], changedPaths: new Set() },
  directives: [],
});
assert.equal(crlfPatch.sources[0].text, "@SYSTEM_TITLE\r\nPRINTL CHANGED\r\n");
assert.equal(crlfPatch.sources[1].text, "\r\n@EXT\r\nPRINTL CHANGED\r\n");
const mixedNewlines = extractSourcePatchDirectives('PATCH("x", "y")\r\n@EXT\rPRINTL x\nRETURN');
assert.equal(mixedNewlines.source, "\r\n@EXT\rPRINTL x\nRETURN");
assert.deepEqual(mixedNewlines.directives, [{ type: "patch", pattern: "x", replacement: "y", flags: "g" }]);
assert.equal(
  parseSourcePatchDirectives('PATCH("needle", "literal\\\\n")')[0]?.replacement,
  "literal\\n",
);
const skippedPatchSource = [
  'PATCH("seed", "first")',
  "[SKIPSTART] ; preserve this control line",
  "@FAKE",
  'PATCH("hidden", "invalid\\\\n")',
  "[SKIPEND]",
  'PATCH("first", "second")',
  "@REAL",
  'PATCH("late", "ignored")',
].join("\n");
const skippedPatch = extractSourcePatchDirectives(skippedPatchSource);
assert.deepEqual(
  skippedPatch.directives.map(({ pattern, replacement }) => [pattern, replacement]),
  [["seed", "first"], ["first", "second"]],
);
assert.equal(
  skippedPatch.source,
  [
    "",
    "[SKIPSTART] ; preserve this control line",
    "@FAKE",
    'PATCH("hidden", "invalid\\\\n")',
    "[SKIPEND]",
    "",
    "@REAL",
    'PATCH("late", "ignored")',
  ].join("\n"),
);
const forcedSkipPatch = extractSourcePatchDirectives([
  ";!; [skipstart] ; hidden",
  "  @FAKE",
  'PATCH("hidden", "ignored")',
  ";^; [sKiPeNd] ; visible",
  'PATCH("visible", "applied")',
].join("\n"));
assert.deepEqual(
  forcedSkipPatch.directives.map(({ pattern, replacement }) => [pattern, replacement]),
  [["visible", "applied"]],
);
assert.equal(forcedSkipPatch.source.split("\n")[0], ";!; [skipstart] ; hidden");
assert.equal(forcedSkipPatch.source.split("\n")[3], ";^; [sKiPeNd] ; visible");
assert.deepEqual(parseSourcePatchDirectives([
  "[　SKIPSTART　]",
  "[　IF　MISSING　]",
  "[SKIPEND]",
  "@FAKE",
  "[ENDIF]",
  "[　SKIPEND　]",
  'PATCH("visible", "applied")',
].join("\n")).map(({ pattern, replacement }) => [pattern, replacement]), [
  ["visible", "applied"],
]);
for (const prefix of [";!;", ";^;"]) {
  const forcedHeader = extractSourcePatchDirectives([
    'PATCH("before", "applied")',
    `${prefix}@REAL`,
    'PATCH("after", "ignored")',
  ].join("\n"));
  assert.deepEqual(
    forcedHeader.directives.map(({ pattern }) => pattern),
    ["before"],
  );
}
const nestedSkipPatch = extractSourcePatchDirectives([
  "[SKIPSTART]",
  "@FAKE",
  "[SKIPSTART]",
  'PATCH("hidden", "ignored")',
  "[SKIPEND]",
  'PATCH("after-nested", "applied")',
  "[SKIPEND]",
  'PATCH("after-unmatched", "also-applied")',
].join("\n"));
assert.deepEqual(
  nestedSkipPatch.directives.map(({ pattern }) => pattern),
  ["after-nested", "after-unmatched"],
);
const conditionalSkipPatch = extractSourcePatchDirectives([
  'PATCH("MARKER", "FIRST")',
  "[SKIPSTART]",
  '[IF "MISSING;]" ]',
  "[SKIPEND]",
  "@FAKE",
  "[ENDIF]",
  "[SKIPEND]",
  'PATCH("FIRST", "SECOND")',
  "@REAL",
].join("\n"));
assert.deepEqual(
  conditionalSkipPatch.directives.map(({ pattern, replacement }) => [pattern, replacement]),
  [["MARKER", "FIRST"], ["FIRST", "SECOND"]],
);
const sources = [
  { path: "ERB/TARGET.ERB", text: "@TARGET\nPRINTL apple red RED\n", layer: 0 },
  { path: "ERB/OTHER.ERB", text: "@OTHER\nPRINTL apple red\n", layer: 0 },
  { path: "ERB/FULL.ERB", text: "@FULL\nPRINTL old\n", layer: 0 },
];
const overlay = applySourcePatches(sources, directives);

assert.match(overlay.memory[0].text, /banana blue blue/);
assert.match(overlay.memory[1].text, /banana red/);
assert.equal(overlay.memory[2].text, "@FULL\nPRINTL replaced\n");
assert.match(overlay.raw[0].text, /apple red RED/);
assert.deepEqual([...overlay.changedPaths].sort(), [
  "ERB/FULL.ERB",
  "ERB/OTHER.ERB",
  "ERB/TARGET.ERB",
]);

const scopedPatch = applySourcePatches(
  [
    { path: "ERB/TARGET.ERB", text: "x x X\n", layer: 0 },
    { path: "ERH/HEADER.ERH", text: "x x X\n", layer: 0 },
  ],
  [{ type: "patch", pattern: "x", replacement: "y", flags: "i" }],
);
assert.equal(scopedPatch.memory[0]?.text, "y x X\n");
assert.equal(scopedPatch.memory[1]?.text, "x x X\n");

const extensionFiles = new Map([
  [
    "extension.json",
    new TextEncoder().encode('{"apiVersion":1,"id":"fixture","name":"Fixture"}'),
  ],
  [
    "PATCH.ERB",
    new TextEncoder().encode(
      'PATCH("Original", "Patched") ; description\n@EXTENSION_FUNCTION\nPRINTL Extension\nRETURN\n',
    ),
  ],
  [
    "HOTKEY.ERB",
    new TextEncoder().encode(
      'PATCH("Extension raw", "Extension patched")\n@HOTKEY(KEY)\nPRINTL Extension raw\nRETURN -1\n',
    ),
  ],
  [
    "hotkey.erb",
    new TextEncoder().encode(
      "@HOTKEY(KEY)\nPRINTL Lower-case hotkey\nRETURN -1\n",
    ),
  ],
]);
function readOnlyExtensionProvider(files) {
  return {
    identity: "fixture",
    writable: false,
    async list(path) {
      const prefix = path ? `${path}/` : "";
      const entries = new Map();
      for (const file of files.keys()) {
        if (!file.startsWith(prefix)) continue;
        const name = file.slice(prefix.length).split("/", 1)[0];
        if (!name) continue;
        const entryPath = `${prefix}${name}`;
        entries.set(entryPath, {
          path: entryPath,
          directory: file.length > entryPath.length,
        });
      }
      return [...entries.values()];
    },
    async readFile(path) {
      return files.get(path) ?? null;
    },
    async writeFile() {
      throw new Error("read-only");
    },
  };
}

const diagnosticFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"diagnostic"}')],
  ["PATCH.ERB", new TextEncoder().encode([
    'PATCHWITHFILENAME("GAME\\\\.ERB$", "seed", "fruit", "g", 2)',
    'PATCH("not-present", "unused")',
  ].join("\n"))],
]);
const diagnosticExtension = await loadExtension(readOnlyExtensionProvider(diagnosticFiles));
const diagnosticProject = {
  profile: "emuEe",
  sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL seed seed\n", layer: 0 }],
  dataFiles: [],
};
const report = { patches: [], warnings: [] };
const diagnosticResult = applyExtensions(diagnosticProject, [diagnosticExtension], report);
assert.match(diagnosticResult.sources[0].text, /fruit fruit/);
assert.deepEqual(report.patches.map(({ id, matches, expected }) => [id, matches, expected]), [
  ["diagnostic", 2, 2], ["diagnostic", 0, undefined],
]);
assert.deepEqual(report.patches[0].paths, ["GAME.ERB"]);
assert.equal(report.warnings.length, 1);
assert.throws(
  () => applyExtensions({ ...diagnosticProject, sources: [{ ...diagnosticProject.sources[0], text: "seed" }] }, [diagnosticExtension]),
  /expected 2 patch matches, found 1/,
);
assert.throws(() => parseSourcePatchDirectives('PATCH("a", "b", "g", -1)'), /non-negative integer/);
assert.throws(() => parseSourcePatchDirectives('PATCH("a", "b", "g", 1.5)'), /non-negative integer/);
assert.equal(parseSourcePatchDirectives('PATCHBYFILENAME("GAME", "body", 1)')[0].expected, 1);

const matchModes = await loadExtension(readOnlyExtensionProvider(new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"matches"}')],
  ["PATCH.ERB", new TextEncoder().encode([
    'PATCHWITHFILENAME("GAME", "a", "a", "", 1)',
    'PATCHWITHFILENAME("GAME", "(?:)", "", "g", 3)',
    'PATCHBYFILENAME("NO_SUCH_FILE", "content", 0)',
  ].join("\n"))],
])));
const modesReport = { patches: [], warnings: [] };
applyExtensions({
  profile: "emuEe",
  sources: [{ path: "GAME.ERB", text: "aa", layer: 0 }],
}, [matchModes], modesReport);
assert.deepEqual(modesReport.patches.map(patch => patch.matches), [1, 3, 0]);
assert.deepEqual(modesReport.warnings, []);

const conditionalFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"conditional"}')],
  ["PATCH.ERB", new TextEncoder().encode([
    "[IF_DEBUG]",
    'PATCH("Original", "Debug")',
    "[ELSE]",
    'PATCH("Original", "Release")',
    "[ENDIF]",
    "[IF MISSING]",
    "@INACTIVE",
    "[ENDIF]",
    ';!;PATCH("forced", "active")',
    ';^;PATCH("caret", "active")',
    "[IF FEATURE]",
    'PATCH("macro", "defined")',
    "[ELSE]",
    'PATCH("macro", "missing")',
    "[ENDIF]",
    "@EXT",
    "RETURN",
  ].join("\n"))],
]);
const conditional = await loadExtension(readOnlyExtensionProvider(conditionalFiles));
for (const [debugMode, expected] of [[false, "Release"], [true, "Debug"]]) {
  const patched = applyExtension({
    profile: "emuEe",
    debugMode,
    sources: [
      { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
    ],
    dataFiles: [],
  }, conditional);
  assert.match(patched.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "",
    new RegExp(`PRINTL ${expected} active active defined`));
}
const renamedConditionalFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"renamed"}')],
  ["PATCH.ERB", new TextEncoder().encode([
    "[IF [[enabled]]]",
    'PATCH("Original", "Renamed")',
    "[ENDIF]",
    "@EXT",
    "RETURN",
  ].join("\n"))],
]);
const renamedConditional = await loadExtension(readOnlyExtensionProvider(renamedConditionalFiles));
const renamedResult = applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 },
  ],
  dataFiles: [
    { path: "emuera.config", text: "UseRenameFile:YES\n" },
    { path: "CSV/_Rename.csv", text: "FEATURE,enabled\n" },
  ],
}, renamedConditional);
assert.match(renamedResult.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL Renamed/);
for (const [prefix, debugMode, expected] of [[";!;", false, true], [";^;", false, true], [";#;", true, true], [";#;", false, false]]) {
  const renamedPrefix = applyExtensionSources({
    profile: "emuEe",
    debugMode,
    renames: [{ key: "[[EMPTY]]", value: "" }, { key: "[[VALUE]]", value: "renamed" }],
    sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 }],
  }, renamedConditional, [{
    path: "PATCH.ERB",
    text: `[[EMPTY]]${prefix}PATCH("Original", "[[VALUE]]")\n@EXT\nRETURN\n`,
    layer: 0,
  }]);
  assert.match(renamedPrefix.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", expected ? /PRINTL \[\[VALUE\]\]/ : /PRINTL Original/);
  if (expected) assert.equal(renamedPrefix.sources.find(({ path }) => path === "PATCH.ERB")?.text, "\n@EXT\nRETURN\n");
}
const generatedPrefix = applyExtensionSources({
  profile: "emuEe",
  renames: [{ key: "[[PREFIX]]", value: ";!;" }],
  sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 }],
}, renamedConditional, [{ path: "PATCH.ERB", text: '[[PREFIX]]PATCH("Original", "Patched")\n@EXT\nRETURN\n', layer: 0 }]);
assert.match(generatedPrefix.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL Patched/);

const conditionalHeaderFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"header"}')],
  ["HEADER.ERH", new TextEncoder().encode([
    "[IF FUTURE]",
    'PATCH("one", "wrong")',
    "[ENDIF]",
    "#DEFINE PRESENT 1",
    "[IF PRESENT]",
    'PATCH("one", "right")',
    "[ENDIF]",
    "#DEFINE FUTURE 1",
  ].join("\n"))],
  ["MAIN.ERB", new TextEncoder().encode("@EXT\nRETURN\n")],
]);
const conditionalHeader = await loadExtension(readOnlyExtensionProvider(conditionalHeaderFiles));
const headerResult = applyExtension({
  profile: "emuEe",
  sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL one\n", layer: 0 }],
  dataFiles: [],
}, conditionalHeader);
assert.match(headerResult.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL right/);

const invalidConditionalFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"conditional-invalid"}')],
  ["MAIN.ERB", new TextEncoder().encode('[IF_DEBUG]\nPATCH("[", "x")\n[ENDIF]\n@EXT\nRETURN\n')],
]);
const invalidConditional = await loadExtension(readOnlyExtensionProvider(invalidConditionalFiles));
assert.doesNotThrow(() => applyExtension({
  profile: "emuEe",
  debugMode: false,
  sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nRETURN\n", layer: 0 }],
}, invalidConditional));
assert.throws(() => applyExtension({
  profile: "emuEe",
  debugMode: true,
  sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nRETURN\n", layer: 0 }],
}, invalidConditional), /invalid source regular expression/);

const orderedHeaders = [
  { path: "Z.ERH", text: "#DEFINE Z_FLAG 1\n", layer: 0 },
  { path: "A.ERH", text: "[IF Z_FLAG]\n#DEFINE FEATURE 1\n[ENDIF]\n", layer: 0 },
  { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
];
const defaultOrder = applyExtension({ profile: "emuEe", sources: orderedHeaders, dataFiles: [] }, conditional);
assert.match(defaultOrder.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active defined/);
const sortedOrder = applyExtension({
  profile: "emuEe",
  sources: orderedHeaders,
  dataFiles: [{ path: "emuera.config", text: "SortWithFilename:YES\n" }],
}, conditional);
assert.match(sortedOrder.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active missing/);

const unicodeOrderSources = [
  { path: "\u{10000}.ERH", text: "[IF BASE]\n#DEFINE FEATURE 1\n[ENDIF]\n", layer: 0 },
  { path: "\ue000.ERH", text: "#DEFINE BASE 1\n", layer: 0 },
  { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
];
for (const [sort, expected] of [[false, "missing"], [true, "defined"]]) {
  const result = applyExtension({
    profile: "emuEe",
    sources: unicodeOrderSources,
    dataFiles: [{ path: "emuera.config", text: `SortWithFilename:${sort ? "YES" : "NO"}\n` }],
  }, conditional);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", new RegExp(`active active ${expected}`));
  assert.deepEqual(result.sources.slice(0, 3).map(({ path }) => path), unicodeOrderSources.map(({ path }) => path));
}

const elseIfFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"elseif"}')],
  ["PATCH.ERB", new TextEncoder().encode([
    "[IF_DEBUG]",
    'PATCH("Original", "Debug")',
    "[ELSEIF\u0085FEATURE]",
    'PATCH("Original", "Defined")',
    "[ELSE]",
    'PATCH("Original", "Missing")',
    "[ENDIF]",
    "@EXT",
    "RETURN",
  ].join("\n"))],
]);
const elseIfExtension = await loadExtension(readOnlyExtensionProvider(elseIfFiles));
const elseIfResult = applyExtension({
  profile: "emuEe",
  debugMode: false,
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 },
  ],
}, elseIfExtension);
assert.match(elseIfResult.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL Defined/);
const unicodeConditionalSources = elseIfExtension.rawSources.map((source) => ({
  ...source,
  text: source.text.replace("[ELSEIF\u0085FEATURE]", "\u0085[ELSEIF\u0085FEATURE]"),
}));
const unicodeConditional = applyExtensionSources({
  profile: "emuEe",
  debugMode: false,
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 },
  ],
}, elseIfExtension, unicodeConditionalSources);
assert.match(unicodeConditional.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL Defined/);

for (const whitespace of ["\u2028", "\u2029"]) {
  assert.deepEqual(parseSourcePatchDirectives(`[IF${whitespace}FEATURE]\nPATCH("x", "wrong")\n[ELSE]\nPATCH("x", "right")\n[ENDIF]`), [
    { type: "patch", pattern: "x", replacement: "right", flags: "g" },
  ]);
  const sources = elseIfExtension.rawSources.map((source) => ({
    ...source,
    text: source.text.replace("[ELSEIF\u0085FEATURE]", `[ELSEIF${whitespace}FEATURE]`),
  }));
  for (const [defined, expected] of [[true, "Defined"], [false, "Missing"]]) {
    const result = applyExtensionSources({
      profile: "emuEe",
      debugMode: false,
      sources: [
        { path: "HEADER.ERH", text: defined ? "#DEFINE FEATURE 1\n" : "", layer: 0 },
        { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 },
      ],
    }, elseIfExtension, sources);
    assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", new RegExp(`PRINTL ${expected}`));
  }
}

const continuedHeader = applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "{\n#DEFINE FIRST\n[IF NEVER]\n}\n#DEFINE FEATURE 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
  ],
  dataFiles: [],
}, conditional);
assert.match(continuedHeader.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active defined/);
const continuedApostrophe = applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE FIRST It's {\n[IF NEVER]\n}\n#DEFINE FEATURE 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
  ],
}, conditional);
assert.match(continuedApostrophe.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active defined/);
const continuedQuote = applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: '#DEFINE FIRST "unfinished {\n[IF NEVER]\nfinished"\n}\n#DEFINE FEATURE 1\n', layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
  ],
}, conditional);
assert.match(continuedQuote.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active defined/);
for (const form of ['@"%F("{")%"', '@"%F("a;{")%"', '@"%F(@\'%G("{")%\')%"', '@"\\@1?%F("{")%#no\\@"', '@"\\@1?\\@1?%F("{")%#no\\@#no\\@"', '@"\\@1?yes#no\\@ \\@1?%F("{")%#no\\@"', '@"%F(\\@1?1#0\\@, "{")%"', '@"\\@1?\\@(\\@1?1#0\\@)?%F("{")%#no\\@#no\\@"']) {
  const result = applyExtension({
    profile: "emuEe",
    sources: [
      { path: "HEADER.ERH", text: `#DEFINE FIRST ${form} {\n[IF NEVER]\n}\n#DEFINE FEATURE 1\n`, layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
    ],
  }, conditional);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active defined/);
}
for (const [open, close] of [["[[OPEN]]", "}"], ["{", "[[CLOSE]]"]]) {
  const result = applyExtension({
    profile: "emuEe",
    renames: [{ key: "[[OPEN]]", value: "{" }, { key: "[[CLOSE]]", value: "}" }],
    sources: [
      { path: "HEADER.ERH", text: `#DEFINE FIRST ${open}\n[IF NEVER]\n${close}\n#DEFINE FEATURE 1\n`, layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
    ],
  }, conditional);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active defined/);
}
const originalPatch = applyExtensionSources({
  profile: "emuEe",
  renames: [
    { key: "[[OPEN]]", value: "{" },
    { key: "[[CLOSE]]", value: "}" },
    { key: "[[KEY]]", value: "renamed" },
  ],
  sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL KEY\n", layer: 0 }],
}, conditional, [{
  path: "PATCH.ERB",
  text: '[[OPEN]]\nPATCH("KEY", "[[KEY]]")\n[[CLOSE]]\n@EXT\nRETURN\n',
  layer: 0,
}]);
assert.match(originalPatch.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL \[\[KEY\]\]/);
const singleRename = applyExtensionSources({
  profile: "emuEe",
  renames: [{ key: "[[FIRST]]", value: "[[SECOND]]" }, { key: "[[SECOND]]", value: "FEATURE" }],
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 },
  ],
}, elseIfExtension, elseIfExtension.rawSources.map((source) => ({
  ...source,
  text: source.text.replace("[ELSEIF\u0085FEATURE]", "[ELSEIF [[FIRST]]]"),
})));
assert.match(singleRename.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL Missing/);
const continuedDefinition = applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE {\nFEATURE\n1\n}\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
  ],
  dataFiles: [],
}, conditional);
assert.match(continuedDefinition.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /active active defined/);
const continuedSeparatorSources = [
  { path: "HEADER.ERH", text: "{\n#DEFINE FEATURE\n1\n}\n", layer: 0 },
  { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
];
const continuedWithoutSeparator = applyExtension({
  profile: "emuEe",
  sources: continuedSeparatorSources,
  dataFiles: [{ path: "CSV/_Replace.csv", text: 'ReplaceContinuationBR,""\n' }],
}, conditional);
assert.match(continuedWithoutSeparator.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "",
  /active active defined/);
const configuredEmptySeparator = applyExtension({
  profile: "emuEe",
  sources: continuedSeparatorSources,
  dataFiles: [{ path: "emuera.config", text: 'ReplaceContinuationBR:""\n' }],
}, conditional);
assert.match(configuredEmptySeparator.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "",
  /active active missing/);
const configuredUnquotedEmptySeparator = applyExtension({
  profile: "emuEe",
  sources: continuedSeparatorSources,
  dataFiles: [{ path: "emuera.config", text: "ReplaceContinuationBR:\n" }],
}, conditional);
assert.match(configuredUnquotedEmptySeparator.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "",
  /active active missing/);
const configuredTrailingSeparator = applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "{\n#DEFINE FEATURE\n}\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
  ],
  dataFiles: [{ path: "emuera.config", text: "ReplaceContinuationBR:X\n" }],
}, conditional);
assert.match(configuredTrailingSeparator.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "",
  /active active missing/);
const disabledReplaceFile = applyExtension({
  profile: "emuEe",
  sources: continuedSeparatorSources,
  dataFiles: [
    { path: "emuera.config", text: "UseReplaceFile:NO\n" },
    { path: "CSV/_Replace.csv", text: 'ReplaceContinuationBR,""\n' },
  ],
}, conditional);
assert.match(disabledReplaceFile.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "",
  /active active defined/);

const continuedConditional = extractSourcePatchDirectives([
  "[IF {",
  "FEATURE],",
  "}",
  'PATCH("one", "wrong")',
  "[ENDIF]",
  "@EXT",
].join("\n"));
assert.deepEqual(continuedConditional.directives, []);
const continuedConditionalDefined = applyExtensionSources({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL one\n", layer: 0 },
  ],
}, conditional, [{
  path: "PATCH.ERB",
  text: '[IF {\nFEATURE],\n}\nPATCH("one", "two")\n[ENDIF]\n@EXT\nRETURN\n',
  layer: 0,
}]);
assert.match(continuedConditionalDefined.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL two/);
assert.equal(continuedConditionalDefined.sources.find(({ path }) => path === "PATCH.ERB")?.text,
  "[IF {\nFEATURE],\n}\n\n[ENDIF]\n@EXT\nRETURN\n");
for (const condition of ["[IF{\nFEATURE]\n}", "[IF {\nFEATURE]\n}", "[ IF FEATURE]", "[\tIF FEATURE]", "[　IF FEATURE]", "[{\nIF FEATURE]\n}"]) {
  const result = applyExtensionSources({
    profile: "emuEe",
    debugMode: false,
    sources: [
      { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL original\n", layer: 0 },
    ],
  }, conditional, [{
    path: "PATCH.ERB",
    text: `${condition}\nPATCH("original", "defined")\n[ELSE]\nPATCH("original", "missing")\n[ENDIF]\n@EXT\nRETURN\n`,
    layer: 0,
  }]);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL defined/);
}
for (const [parts, debugMode, macro] of [
  [["", "1"], false, "FEATURE__1_"],
  [["", "; comment", "1"], false, "FEATURE__1_"],
  [["", ";#;", "1"], false, "FEATURE__1_"],
  [["", ";#;", "1"], true, "FEATURE___1_"],
  [["", ";!;", "1"], false, "FEATURE___1_"],
  [["; comment", "1"], false, "FEATURE_1_"],
]) {
  const result = applyExtensionSources({
    profile: "emuEe",
    debugMode,
    sources: [
      { path: "HEADER.ERH", text: ["{", "#DEFINE FEATURE", ...parts, "}"].join("\n"), layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL original\n", layer: 0 },
    ],
    dataFiles: [{ path: "emuera.config", text: "ReplaceContinuationBR:_\n" }],
  }, conditional, [{
    path: "PATCH.ERB",
    text: `[IF ${macro}]\nPATCH("original", "defined")\n[ELSE]\nPATCH("original", "missing")\n[ENDIF]\n@EXT\nRETURN\n`,
    layer: 0,
  }]);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL defined/, parts.join(" | "));
}
for (const condition of ["[IF FEATURE]", "[IF \u3000FEATURE]"]) {
  const result = applyExtensionSources({
    profile: "emuEe",
    sources: [
      { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL original\n", layer: 0 },
    ],
    dataFiles: [{ path: "emuera.config", text: "SystemAllowFullSpace:NO\n" }],
  }, conditional, [{
    path: "PATCH.ERB",
    text: `${condition}\nPATCH("original", "defined")\n[ELSE]\nPATCH("original", "missing")\n[ENDIF]\n@EXT\nRETURN\n`,
    layer: 0,
  }]);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL defined/);
}
for (const whitespace of [" ", "\u0085"]) {
  const result = applyExtensionSources({
    profile: "emuEe",
    sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL original\n", layer: 0 }],
  }, conditional, [{
    path: "PATCH.ERB",
    text: `[IF {\n${whitespace};!;MISSING]\n}\nPATCH("original", "wrong")\n[ELSE]\nPATCH("original", "right")\n[ENDIF]\n@EXT\nRETURN\n`,
    layer: 0,
  }]);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL right/);
}
for (const [whitespace, expected] of [[" ", "defined"], ["\uFEFF", "missing"]]) {
  const result = applyExtensionSources({
    profile: "emuEe",
    sources: [
      { path: "HEADER.ERH", text: "#DEFINE FEATURE 1\n", layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL original\n", layer: 0 },
    ],
  }, conditional, [{
    path: "PATCH.ERB",
    text: `[IF {\n${whitespace}FEATURE]\n}\nPATCH("original", "defined")\n[ELSE]\nPATCH("original", "missing")\n[ENDIF]\n@EXT\nRETURN\n`,
    layer: 0,
  }]);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", new RegExp(`PRINTL ${expected}`));
}
const longHeaderParts = Array.from({ length: 4000 }, (_, index) => [
  "plain text continuation ; comment",
  '"quoted; continuation" ; comment',
  '@"formatted; continuation" ; comment',
][index % 3]);
const longHeader = ["@HEADER", "PRINTFORML {", ...longHeaderParts, "}", "#DEFINE FEATURE 1"].join("\n");
const macroAfterLongContinuation = applyExtensionSources({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: longHeader, layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL original\n", layer: 0 },
  ],
}, conditional, [{
  path: "PATCH.ERB",
  text: '[IF FEATURE]\nPATCH("original", "defined")\n[ENDIF]\n@EXT\nRETURN\n',
  layer: 0,
}]);
assert.match(macroAfterLongContinuation.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL defined/);
for (const [header, renames] of [
  [['#DEFINE FIRST "unfinished {', ...Array(1000).fill("alpha; beta ".repeat(8)), 'closed"', "}", "#DEFINE FEATURE 1"].join("\n"), []],
  [['#DEFINE FIRST @"unfinished %FOO% {', ...Array(1000).fill("alpha; beta ".repeat(8)), 'closed"', "}", "#DEFINE FEATURE 1"].join("\n"), []],
  [['#DEFINE FIRST @"unfinished %FOO% {', ...Array(1000).fill("alpha %ITEM% ; beta ".repeat(5)), 'closed"', "}", "#DEFINE FEATURE 1"].join("\n"), []],
  [['#DEFINE FIRST @"unfinished %FOO% {', ...Array(1000).fill("alpha=1; beta ".repeat(8)), 'closed"', "}", "#DEFINE FEATURE 1"].join("\n"), []],
  [["#DEFINE FIRST 'unfinished {", ...Array(1000).fill("alpha; beta ".repeat(8)), "closed'", "}", "#DEFINE FEATURE 1"].join("\n"), []],
  [["#DEFINE FIRST @'unfinished %FOO% {", ...Array(1000).fill("alpha; beta ".repeat(8)), "closed'", "}", "#DEFINE FEATURE 1"].join("\n"), []],
  [["#DEFINE FIRST {", ...Array(1000).fill("[[R]]".repeat(20)), "}", "#DEFINE FEATURE 1"].join("\n"), [{ key: "[[R]]", value: "A" }]],
]) {
  const result = applyExtensionSources({
    profile: "emuEe",
    renames,
    sources: [
      { path: "HEADER.ERH", text: header, layer: 0 },
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL original\n", layer: 0 },
    ],
  }, conditional, [{
    path: "PATCH.ERB",
    text: '[IF FEATURE]\nPATCH("original", "defined")\n[ENDIF]\n@EXT\nRETURN\n',
    layer: 0,
  }]);
  assert.match(result.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL defined/);
}
const singleLineContinuation = extractSourcePatchDirectives([
  "{",
  'PATCH("one", "two")',
  "}",
  "@EXT",
].join("\n"));
assert.deepEqual(singleLineContinuation.directives, [
  { type: "patch", pattern: "one", replacement: "two", flags: "g" },
]);
assert.equal(singleLineContinuation.source, "\n\n\n@EXT");
const multiLineContinuation = extractSourcePatchDirectives([
  "{",
  'PATCH("one",',
  '"two")',
  "}",
  "@EXT",
].join("\n"));
assert.equal(multiLineContinuation.directives.length, 0);

const conditionalNoMacro = applyExtension({
  profile: "emuEe",
  sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 }],
  dataFiles: [],
}, conditional);
assert.match(conditionalNoMacro.sources[0].text, /PRINTL Release active active missing/);
const caseSensitive = applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE feature 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
  ],
  dataFiles: [{ path: "emuera.config", text: "IgnoreCase:NO\n" }],
}, conditional);
assert.match(caseSensitive.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "",
  /PRINTL Release active active missing/);
const configWhitespace = (suffix) => applyExtension({
  profile: "emuEe",
  sources: [
    { path: "HEADER.ERH", text: "#DEFINE feature 1\n", layer: 0 },
    { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original forced caret macro\n", layer: 0 },
  ],
  dataFiles: [{ path: "emuera.config", text: `IgnoreCase:NO${suffix}\n` }],
}, conditional).sources.find(({ path }) => path === "GAME.ERB")?.text ?? "";
assert.match(configWhitespace("\u0085"), /PRINTL Release active active missing/);
assert.match(configWhitespace("\ufeff"), /PRINTL Release active active defined/);


const extensionProgress = [];
await assert.rejects(
  loadExtension(readOnlyExtensionProvider(new Map([
    ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"invalid-patch"}')],
    ["PATCH.ERB", new TextEncoder().encode('PATCHWITHFILENAME("MAIN", "[", "x")\n@PATCH\nRETURN\n')],
  ]))),
  /invalid source regular expression/,
);
const loaded = await loadExtension(readOnlyExtensionProvider(extensionFiles), {
  onProgress: (progress) => extensionProgress.push(progress),
});
assert.ok(extensionProgress.some(({ processedBytes }) => processedBytes > 0));
const merged = applyExtension(
  {
    profile: "emuEe",
    sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 }],
    dataFiles: [],
    hotkeySource: { path: "HOTKEY.ERB", text: "@HOTKEY(KEY)\nPRINTL Project\nRETURN -1\n", layer: 0 },
  },
  loaded,
);
assert.match(merged.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL Patched/);
assert.doesNotMatch(merged.sources.find(({ path }) => path === "PATCH.ERB")?.text ?? "", /^PATCH/m);
assert.equal(merged.sources.find(({ path }) => path === "PATCH.ERB")?.layer, 100);
assert.match(loaded.rawSources[0].text, /^PATCH/m);
assert.match(loaded.rawHotkeySource?.text ?? "", /^PATCH/m);
assert.equal(loaded.bundle.hotkeySource?.path, "HOTKEY.ERB");
assert.deepEqual(loaded.rawSources.map(({ path }) => path), ["PATCH.ERB"]);
assert.match(merged.hotkeySource?.text ?? "", /Extension patched/);
assert.doesNotMatch(merged.hotkeySource?.text ?? "", /Lower-case hotkey/);
assert.doesNotMatch(merged.hotkeySource?.text ?? "", /PRINTL Project/);
assert(loaded.overlay.changedPaths.has("HOTKEY.ERB"));
const lowPriorityFiles = new Map(extensionFiles);
lowPriorityFiles.set(
  "extension.json",
  new TextEncoder().encode('{"apiVersion":1,"id":"fixture","priority":-1}'),
);
lowPriorityFiles.set("CSV/GAMEBASE.CSV", new TextEncoder().encode("コード,2\nタイトル,Extension\n"));
lowPriorityFiles.set("CSV/_Rename.csv", new TextEncoder().encode("Old,Extension\n"));
lowPriorityFiles.set("CSV/ABL.CSV", new TextEncoder().encode("0,Extension\n"));
const lowPriority = await loadExtension(readOnlyExtensionProvider(lowPriorityFiles));
const lowPriorityMerged = applyExtension(
  {
    profile: "emuEe",
    sources: [],
    dataFiles: [],
    hotkeySource: { path: "HOTKEY.ERB", text: "@HOTKEY(KEY)\nPRINTL Project\nRETURN -1\n", layer: 0 },
  },
  lowPriority,
);
assert.match(lowPriorityMerged.hotkeySource?.text ?? "", /PRINTL Project/);
const projectDataFiles = [
  { path: "CSV/GAMEBASE.CSV", text: "コード,1\nタイトル,Project\n" },
  { path: "CSV/_Rename.csv", text: "Old,Project\n" },
  { path: "CSV/ABL.CSV", text: "0,Project\n" },
];
const lowPriorityData = applyExtension(
  { profile: "emuEe", sources: [], dataFiles: projectDataFiles },
  lowPriority,
).dataFiles;
for (const path of projectDataFiles.map(({ path }) => path)) {
  assert.deepEqual(
    lowPriorityData
      .filter((file) => file.path === path)
      .map((file) => [file.text, file.layer]),
    [
      [lowPriority.bundle.dataFiles.find((file) => file.path === path)?.text, -1],
      [projectDataFiles.find((file) => file.path === path)?.text, 0],
    ],
  );
}
const highPriorityFiles = new Map(lowPriorityFiles);
highPriorityFiles.set(
  "extension.json",
  new TextEncoder().encode('{"apiVersion":1,"id":"fixture","priority":100}'),
);
const highPriority = await loadExtension(readOnlyExtensionProvider(highPriorityFiles));
const highPriorityData = applyExtension(
  { profile: "emuEe", sources: [], dataFiles: projectDataFiles },
  highPriority,
).dataFiles;
for (const path of projectDataFiles.map(({ path }) => path)) {
  assert.deepEqual(
    highPriorityData
      .filter((file) => file.path === path)
      .map((file) => [file.text, file.layer]),
    [
      [projectDataFiles.find((file) => file.path === path)?.text, 0],
      [highPriority.bundle.dataFiles.find((file) => file.path === path)?.text, 100],
    ],
  );
}
const editedExtension = loaded.rawSources.map((source) => ({
  ...source,
  text: source.text.replace('"Patched"', '"Edited"'),
}));
const editedHotkey = {
  ...loaded.rawHotkeySource,
  text: loaded.rawHotkeySource?.text.replace("PRINTL Extension raw", "PRINTL Extension edited"),
};
const rebuilt = applyExtensionSources(
  {
    profile: "emuEe",
    sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL Original\n", layer: 0 }],
    dataFiles: [],
    hotkeySource: { path: "HOTKEY.ERB", text: "@HOTKEY(KEY)\nPRINTL Project\nRETURN -1\n", layer: 0 },
  },
  loaded,
  editedExtension,
  editedHotkey,
);
assert.match(rebuilt.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL Edited/);
assert.doesNotMatch(rebuilt.sources.find(({ path }) => path === "PATCH.ERB")?.text ?? "", /^PATCH/m);
assert.match(rebuilt.hotkeySource?.text ?? "", /Extension edited/);

const collectionFiles = new Map([
  [
    "single/extension.json",
    new TextEncoder().encode('{"apiVersion":1,"id":"single","priority":99}'),
  ],
  [
    "single/MAIN.ERB",
    new TextEncoder().encode("@SINGLE\nRETURN\n"),
  ],
  [
    "alpha/extension.json",
    new TextEncoder().encode('{"apiVersion":1,"id":"alpha","priority":10}'),
  ],
  [
    "alpha/PATCH.ERB",
    new TextEncoder().encode('PATCH("seed", "one")\n@ALPHA\nRETURN\n'),
  ],
  ["alpha/Z.ERB", new TextEncoder().encode("@COLLISION\nPRINTL alpha\nRETURN\n")],
  ["alpha/HOTKEY.ERB", new TextEncoder().encode("@HOTKEY(KEY)\nPRINTL alpha\nRETURN -1\n")],
  ["alpha/CSV/LAYER.CSV", new TextEncoder().encode("0,alpha\n")],
  [
    "zeta/extension.json",
    new TextEncoder().encode('{"apiVersion":1,"id":"zeta","priority":10}'),
  ],
  [
    "zeta/PATCH.ERB",
    new TextEncoder().encode('PATCH("one", "two")\n@ZETA\nRETURN\n'),
  ],
  ["zeta/A.ERB", new TextEncoder().encode("@COLLISION\nPRINTL zeta\nRETURN\n")],
  ["zeta/HOTKEY.ERB", new TextEncoder().encode("@HOTKEY(KEY)\nPRINTL zeta\nRETURN -1\n")],
  ["zeta/CSV/LAYER.CSV", new TextEncoder().encode("0,zeta\n")],
  [
    "disabled/extension.json",
    new TextEncoder().encode('{"apiVersion":1,"id":"disabled","enabled":false}'),
  ],
  ["disabled/MAIN.ERB", new TextEncoder().encode("@DISABLED\nRETURN\n")],
  [
    "nested/inner/extension.json",
    new TextEncoder().encode('{"apiVersion":1,"id":"nested"}'),
  ],
  ["nested/inner/MAIN.ERB", new TextEncoder().encode("@NESTED\nRETURN\n")],
]);
const selection = await loadExtensionSelection(readOnlyExtensionProvider(collectionFiles));
assert.equal(selection.collection, true);
assert.deepEqual(selection.extensions.map(({ manifest }) => manifest.id), ["alpha", "zeta", "single"]);
assert.match(selection.signature, /^collection\nalpha\0/);
assert.equal(selection.extensions[0]?.packagePath, "alpha");
assert.equal(selection.extensions[0]?.provider.identity.includes("alpha"), true);

const available = await discoverExtensionPackages(readOnlyExtensionProvider(collectionFiles));
assert.ok(available.some(pkg => pkg.packagePath === "disabled" && pkg.manifest.enabled === false));
const overridden = await loadExtensionSelection(
  readOnlyExtensionProvider(collectionFiles), {},
  new Map([["alpha", { id: "alpha", enabled: false }]]),
);
assert.deepEqual(overridden.extensions.map(({ manifest }) => manifest.id), ["zeta", "single"]);
await assert.rejects(
  loadExtensionSelection(readOnlyExtensionProvider(collectionFiles), {}, new Map([["alpha", { id: "old", enabled: false }]])),
  /changed from old to alpha; reconfigure/,
);

const autoFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"ignored-root"}')],
  ["base/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"base","version":"1","priority":1}')],
  ["base/A.ERB", new TextEncoder().encode("@BASE\nRETURN\n")],
]);
const dependentFiles = new Map([
  ["extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"addon","priority":2,"dependencies":{"base":">=1"}}')],
  ["A.ERB", new TextEncoder().encode("@ADDON\nRETURN\n")],
]);
const autoRoot = { ...readOnlyExtensionProvider(autoFiles), identity: "auto" };
const dependentRoot = { ...readOnlyExtensionProvider(dependentFiles), identity: "dependent" };
const multiSources = [{ root: autoRoot, automatic: true }, { root: dependentRoot }];
assert.deepEqual((await discoverEnabledManifests(multiSources)).map(({ id }) => id), ["base", "addon"]);
assert.deepEqual((await discoverExtensionPackages(autoRoot, {}, true)).map(({ manifest }) => manifest.id), ["base"]);
const multi = await loadExtensionSources(multiSources);
assert.deepEqual(multi.extensions.map(({ manifest }) => manifest.id), ["base", "addon"]);
assert.deepEqual(multi.sources.map(({ extensions }) => extensions.length), [1, 1]);
assert.deepEqual(multi.sources[0].scanManifests.files.map(({ path }) => path), ["base/extension.json"]);
await assert.rejects(loadExtensionSources([{ root: dependentRoot }]), /requires base/i);
await assert.rejects(loadExtensionSources([multiSources[0], multiSources[0]]), /duplicate extension id/i);
await assert.rejects(loadExtensionSources([{ root: readOnlyExtensionProvider(new Map()) }]), /no extension packages/);
assert.equal(await loadExtensionSources([{ root: readOnlyExtensionProvider(new Map()), automatic: true }]), null);
const disabled = new Map([["base", { id: "base", enabled: false }]]);
assert.equal(await loadExtensionSources([{ ...multiSources[0], overrides: disabled }]), null);

const unicodeFiles = new Map([
  ["\u{10000}/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"astral"}')],
  ["\uE000/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"bmp"}')],
  ["ignored.txt", new Uint8Array()],
]);
const unicodeProvider = readOnlyExtensionProvider(unicodeFiles);
const unicodeSelection = await loadExtensionSelection(unicodeProvider);
const unicodeMembers = extensionCollectionEntries(await unicodeProvider.list(""))
  .map(({ path }) => path);
assert.deepEqual(unicodeMembers, ["\uE000", "\u{10000}"]);
assert.deepEqual(unicodeSelection.sources[0].scanMembers, unicodeMembers);

const layered = applyExtensions(
  {
    profile: "emuEe",
    sources: [
      { path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL seed\n", layer: 0 },
      { path: "BASE.ERB", text: "@COLLISION\nPRINTL base\nRETURN\n", layer: 0 },
    ],
    dataFiles: [{ path: "CSV/LAYER.CSV", text: "0,base\n" }],
    hotkeySource: { path: "HOTKEY.ERB", text: "@HOTKEY(KEY)\nPRINTL base\nRETURN -1\n", layer: 0 },
  },
  selection.extensions.filter(({ manifest }) => manifest.id !== "single"),
);
assert.match(layered.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL two/);
assert.match(layered.hotkeySource?.text ?? "", /PRINTL zeta/);
assert.deepEqual(
  layered.dataFiles?.filter(({ path }) => path === "CSV/LAYER.CSV").map(({ text, layer }) => [text, layer]),
  [["0,base\n", 0], ["0,alpha\n", 1], ["0,zeta\n", 2]],
);
assert.deepEqual(
  layered.sources
    .filter(({ path }) => path === "Z.ERB" || path === "A.ERB" || path === "BASE.ERB")
    .map(({ path, layer }) => [path, layer]),
  [["BASE.ERB", 0], ["Z.ERB", 1], ["A.ERB", 2]],
);

const conflicts = { patches: [], warnings: [] };
applyExtensions(
  {
    profile: "emuEe",
    sources: [{ path: "BASE.ERB", text: "@COLLISION\nRETURN\n@EVENTFIRST\nRETURN\n", layer: 0 }],
    dataFiles: [{ path: "CSV/LAYER.CSV", text: "0,base\n" }],
  },
  selection.extensions.filter(({ manifest }) => manifest.id !== "single"),
  conflicts,
);
assert.ok(conflicts.warnings.some(warning => warning.includes("Function COLLISION")));
assert.ok(conflicts.warnings.some(warning => warning.includes("Data CSV/LAYER.CSV")));
assert.ok(!conflicts.warnings.some(warning => warning.includes("Function EVENTFIRST")));

const editedLayers = applyExtensionsSources(
  {
    profile: "emuEe",
    sources: [{ path: "GAME.ERB", text: "@SYSTEM_TITLE\nPRINTL seed\n", layer: 0 }],
    dataFiles: [],
  },
  selection.extensions.filter(({ manifest }) => manifest.id !== "single"),
  selection.extensions
    .filter(({ manifest }) => manifest.id !== "single")
    .map((extension) => extension.rawSources.map((source) => ({
      ...source,
      text: source.text.replace('"two"', '"three"'),
    }))),
);
assert.match(editedLayers.sources.find(({ path }) => path === "GAME.ERB")?.text ?? "", /PRINTL three/);

const rootAndChildren = new Map(collectionFiles);
rootAndChildren.set(
  "extension.json",
  new TextEncoder().encode('{"apiVersion":1,"id":"root"}'),
);
rootAndChildren.set("ROOT.ERB", new TextEncoder().encode("@ROOT\nRETURN\n"));
const rootSelection = await loadExtensionSelection(readOnlyExtensionProvider(rootAndChildren));
assert.equal(rootSelection.collection, false);
assert.deepEqual(rootSelection.extensions.map(({ manifest }) => manifest.id), ["root"]);

const duplicates = new Map([
  ["first/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"Duplicate"}')],
  ["second/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"duplicate"}')],
]);
await assert.rejects(
  loadExtensionSelection(readOnlyExtensionProvider(duplicates)),
  /duplicate extension id/i,
);
const malformed = new Map([
  ["valid/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"valid"}')],
  ["bad/extension.json", new TextEncoder().encode('{"apiVersion":2,"id":"bad"}')],
]);
await assert.rejects(
  loadExtensionSelection(readOnlyExtensionProvider(malformed)),
  /unsupported; expected 1/,
);
const malformedUtf8 = new Map([
  ["extension.json", Uint8Array.of(0x7b, 0x22, 0x80, 0x22, 0x7d)],
]);
await assert.rejects(
  loadExtension(readOnlyExtensionProvider(malformedUtf8)),
  /valid UTF-8/,
);
const inactive = new Map([
  ["off/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"off","enabled":false}')],
  ["nested/inside/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"inside"}')],
]);
await assert.rejects(
  loadExtensionSelection(readOnlyExtensionProvider(inactive)),
  /no enabled extension packages/,
);
const disabledInvalidFields = new Map([
  ["on/extension.json", new TextEncoder().encode('{"apiVersion":1,"id":"on"}')],
  [
    "off/extension.json",
    new TextEncoder().encode(
      '{"id":"off","enabled":false,"apiVersion":2,"name":7,"targets":null,"priority":1.5}',
    ),
  ],
]);
assert.deepEqual(
  (await loadExtensionSelection(readOnlyExtensionProvider(disabledInvalidFields))).extensions
    .map(({ manifest }) => manifest.id),
  ["on"],
);

const concurrentFiles = new Map();
for (let index = 0; index < 24; index += 1) {
  concurrentFiles.set(
    `mod-${String(index).padStart(2, "0")}/extension.json`,
    new TextEncoder().encode(`{"apiVersion":1,"id":"mod-${index}"}`),
  );
}
const concurrentProvider = readOnlyExtensionProvider(concurrentFiles);
let activeReads = 0;
let peakReads = 0;
const delayedProvider = {
  ...concurrentProvider,
  async readFile(path) {
    if (!path.endsWith("/extension.json")) return concurrentProvider.readFile(path);
    activeReads += 1;
    peakReads = Math.max(peakReads, activeReads);
    await new Promise((resolve) => setTimeout(resolve, 5));
    activeReads -= 1;
    return concurrentProvider.readFile(path);
  },
};
const concurrentSelection = await loadExtensionSelection(delayedProvider);
assert.equal(concurrentSelection.extensions.length, 24);
assert(peakReads > 1, "collection discovery should remain concurrent");
assert(peakReads <= 8, `collection discovery exceeded its concurrency bound: ${peakReads}`);

let preAbortedManifestReads = 0;
const preAbortedManifestProvider = {
  ...readOnlyExtensionProvider(extensionFiles),
  async readFile(path, signal, onProgress) {
    preAbortedManifestReads += 1;
    return readOnlyExtensionProvider(extensionFiles).readFile(path, signal, onProgress);
  },
};
const preAbortedManifest = new AbortController();
preAbortedManifest.abort(new DOMException("aborted", "AbortError"));
await assert.rejects(
  loadExtension(preAbortedManifestProvider, { signal: preAbortedManifest.signal }),
  (error) => error?.name === "AbortError",
);
assert.equal(preAbortedManifestReads, 0);

let releaseManifest;
let emitLateManifestProgress;
const stalledManifest = new Promise((resolve) => { releaseManifest = resolve; });
const cancelledManifestProvider = {
  ...readOnlyExtensionProvider(extensionFiles),
  async readFile(path, signal, onProgress) {
    if (path !== "extension.json") return readOnlyExtensionProvider(extensionFiles).readFile(path, signal, onProgress);
    emitLateManifestProgress = () => onProgress?.(1);
    return stalledManifest;
  },
};
const manifestAbort = new AbortController();
const manifestProgress = [];
const pendingManifest = loadExtension(cancelledManifestProvider, {
  signal: manifestAbort.signal,
  onProgress: (progress) => manifestProgress.push(progress),
});
await new Promise((resolve) => setTimeout(resolve, 0));
manifestAbort.abort(new DOMException("aborted", "AbortError"));
await assert.rejects(pendingManifest, (error) => error?.name === "AbortError");
const manifestProgressCount = manifestProgress.length;
emitLateManifestProgress();
assert.equal(manifestProgress.length, manifestProgressCount);
releaseManifest(new TextEncoder().encode('{"apiVersion":1,"id":"fixture"}'));
console.log("source-patch ok");
