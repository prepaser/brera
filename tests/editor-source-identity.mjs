import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/editor-source-identity-test.mjs";
await build({
  stdin: {
    contents: 'export { applySourceEdits, indexSourceIdentities, remapSourceIdentityMap } from "./web/runtime/editor-source-identity.ts"; export { mapCompileDiagnostics, mapSkippedFunctionDiagnostics, RuntimeCompileError } from "./web/runtime/runtime-types.ts";',
    resolveDir: process.cwd(),
    sourcefile: "editor-source-identity-test.ts",
  },
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
});
const {
  applySourceEdits,
  indexSourceIdentities,
  remapSourceIdentityMap,
  mapCompileDiagnostics,
  mapSkippedFunctionDiagnostics,
  RuntimeCompileError,
} = await import(`${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`);

const oldCase = [{ path: "ERB/MAIN.ERB", layer: 0, text: "old" }];
const renamedCase = [{ path: "erb/main.erb", layer: 0, text: "external" }];
const oldIdentity = indexSourceIdentities(oldCase).identities[0];
applySourceEdits(renamedCase, new Map([[oldIdentity, "temporary"]]), "", oldCase);
assert.equal(renamedCase[0].text, "temporary");

const duplicateOld = [
  { path: "ERB/MAIN.ERB", layer: 0, text: "first" },
  { path: "ERB/MAIN.ERB", layer: 0, text: "second" },
];
const duplicateRenamed = [
  { path: "erb/main.erb", layer: 0, text: "external first" },
  { path: "erb/main.erb", layer: 0, text: "external second" },
];
const duplicateIdentity = indexSourceIdentities(duplicateOld).identities[1];
applySourceEdits(duplicateRenamed, new Map([[duplicateIdentity, "temporary second"]]), "", duplicateOld);
assert.equal(duplicateRenamed[0].text, "external first");
assert.equal(duplicateRenamed[1].text, "temporary second");

const distinctCaseOld = [
  { path: "ERB/Main.ERB", layer: 0, text: "upper" },
  { path: "ERB/main.erb", layer: 0, text: "lower" },
];
const distinctCaseNext = [
  { path: "erb/main.erb", layer: 0, text: "next lower" },
  { path: "erb/Main.ERB", layer: 0, text: "next upper" },
];
const distinctIdentity = indexSourceIdentities(distinctCaseOld).identities[0];
const remapped = remapSourceIdentityMap(
  distinctCaseOld,
  distinctCaseNext,
  [distinctIdentity],
);
assert.equal(remapped.has(distinctIdentity), false);
applySourceEdits(distinctCaseNext, new Map([[distinctIdentity, "must stay external"]]), "", distinctCaseOld);
assert.equal(distinctCaseNext[0].text, "next lower");
assert.equal(distinctCaseNext[1].text, "next upper");

const globalDiagnostic = {
  code: "E_GLOBAL", message: "invalid project", severity: "error",
  span: { source: 0, line: 0, column: 0, length: 0 },
};
const locatedDiagnostic = {
  ...globalDiagnostic, code: "E_BODY", span: { source: 0, line: 3, column: 1, length: 2 },
};
const order = [1, 0];
assert.equal(mapCompileDiagnostics([globalDiagnostic], order)[0].span.source, 0);
assert.equal(mapCompileDiagnostics([locatedDiagnostic], order)[0].span.source, 1);
assert.equal(new RuntimeCompileError([globalDiagnostic], duplicateOld, order).message,
  "project [E_GLOBAL] invalid project");
assert.match(new RuntimeCompileError([locatedDiagnostic], duplicateOld, order).message, /MAIN\.ERB:3:1/);
const skipped = mapSkippedFunctionDiagnostics([{
  name: "SKIPPED", span: globalDiagnostic.span, diagnostics: [globalDiagnostic, locatedDiagnostic],
}], order)[0];
assert.equal(skipped.span.source, 0);
assert.equal(skipped.diagnostics[1].span.source, 1);

console.log("editor source identity ok");
