import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const output = "build/runtime/extension-manifest-test.mjs";
await build({ entryPoints: ["web/runtime/extension-manifest.ts"], outfile: output, bundle: true, format: "esm", platform: "node" });
const { parseExtensionManifest, validateExtensionSet, assertExtensionTarget, extensionTargetValues } = await import(pathToFileURL(`${process.cwd()}/${output}`).href);
const parse = (value, override) => parseExtensionManifest(JSON.stringify(value), override);
const manifest = (id, options = {}) => parse({ apiVersion: 1, id, ...options });

assert.deepEqual(manifest("base"), { apiVersion: 1, id: "base", name: "base", targets: ["*"], priority: 100, enabled: true });
const disabled = { apiVersion: 1, id: "disabled", name: "Visible", description: "  한글 번역  ", version: "1.2.0", priority: 30, enabled: false };
assert.equal(parse(disabled).name, "disabled");
assert.equal(parse(disabled, { includeDisabledDetails: true }).description, "한글 번역");
assert.equal(parse({ ...disabled, description: 42 }, { includeDisabledDetails: true }).description, undefined);
assert.throws(() => manifest("base", { description: 42 }), /description must be a string/);
assert.deepEqual(
  [parse(disabled, { includeDisabledDetails: true }).name, parse(disabled, { includeDisabledDetails: true }).version, parse(disabled, { enabled: true, priority: -5 }).priority],
  ["Visible", "1.2.0", -5],
);
assert.throws(() => parse({ ...disabled, version: "invalid" }, { enabled: true }), /version/);
assert.equal(parse({ ...disabled, priority: "invalid" }, { includeDisabledDetails: true }).priority, 100);
assert.throws(() => parse({ ...disabled, priority: "invalid" }, { enabled: true }), /priority/);
assert.equal(parse({ ...disabled, priority: "invalid" }, { enabled: true, priority: 2 }).priority, 2);
assert.throws(() => parse({ ...disabled, enabled: true, priority: null }), /priority/);

const base = manifest("base", { version: "1.10" });
const dependant = manifest("dependant", { dependencies: { BASE: ">=1.2 <2" } });
validateExtensionSet([base, dependant]);
assert.throws(() => validateExtensionSet([dependant]), /requires BASE/);
assert.throws(() => validateExtensionSet([dependant, base]), /load first/);
assert.throws(() => validateExtensionSet([manifest("base", { version: "2" }), dependant]), /requires BASE/);
assert.throws(() => validateExtensionSet([base, manifest("BASE")]), /duplicate extension id/);
assert.throws(() => validateExtensionSet([manifest("a", { dependencies: { b: "*" } }), manifest("b", { dependencies: { a: "*" } })]), /cycle/);
assert.throws(() => validateExtensionSet([base, manifest("x", { conflicts: ["BASE"] })]), /conflicts/);
assert.throws(() => manifest("x", { dependencies: { base: "^1.2" } }), /invalid/);
assert.throws(() => manifest("x", { dependencies: { base: "*", BASE: "*" } }), /duplicate/);
assert.throws(() => manifest("x", { gameVersion: ">=1.2" }), /invalid/);
assert.throws(() => manifest("x", { targetCodes: ["42suffix"] }), /invalid/);

const game = { profile: "emuEe", sources: [], dataFiles: [
  { path: "CSV/GAMEBASE.CSV", text: "コード,41\nタイトル,First\nバージョン,67\n", layer: 0 },
  { path: "CSV/other/GAMEBASE.CSV", text: "コード,00042suffix\nタイトル,Second\nバージョン,68 beta\n", layer: 1 },
] };
assert.deepEqual(extensionTargetValues(game, "folder"), ["42", "Second", "folder"]);
const targeted = manifest("x", { targetCodes: ["00042"], gameVersion: ">=68 <70" });
assertExtensionTarget(targeted, game, "folder");
assert.throws(() => assertExtensionTarget({ ...targeted, targetCodes: ["41"] }, game, "folder"), /game code/);
assert.throws(() => assertExtensionTarget({ ...targeted, gameVersion: ">=69" }, game, "folder"), /game version/);
assert.throws(() => assertExtensionTarget({ ...targeted, targets: ["first"] }, game, "folder"), /does not target/);
assert.throws(() => assertExtensionTarget(targeted, { ...game, dataFiles: [] }, "folder"), /game code/);
assert.throws(() => assertExtensionTarget({ ...targeted, targetCodes: undefined }, { ...game, dataFiles: [] }, "folder"), /game version/);
const noCode = { ...game, dataFiles: [{ path: "GAMEBASE.CSV", text: "タイトル,Example\nバージョン,68\n" }] };
assert.throws(() => assertExtensionTarget({ ...targeted, targetCodes: ["0"] }, noCode, "folder"), /found none/);
assertExtensionTarget({ ...targeted, targetCodes: ["0"] }, { ...noCode, dataFiles: [{ path: "GAMEBASE.CSV", text: "コード,0\nバージョン,68" }] }, "folder");

console.log("extension manifest ok");
