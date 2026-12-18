import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/input-macro-test.mjs";
await build({
  entryPoints: ["web/runtime/input-macro.ts"],
  bundle: true,
  format: "esm",
  platform: "browser",
  outfile,
});
const { parseInputMacro, parseInputMacroSteps, runInputMacroSteps } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`,
);

assert.deepEqual(parseInputMacro("plain"), ["plain"]);
assert.deepEqual(parseInputMacro(String.raw`C:\games\file)`), [String.raw`C:\games\file)`]);
assert.deepEqual(parseInputMacro(String.raw`literal\r`), [String.raw`literal\r`]);
assert.deepEqual(parseInputMacro("a\nb\r\nc\rd"), ["a", "b", "c", "d"]);
assert.deepEqual(parseInputMacro(String.raw`a\nb`), ["a", "b"]);
assert.deepEqual(parseInputMacro(String.raw`a\\nb`), ["a\\", "b"]);
assert.deepEqual(parseInputMacro(String.raw`a\\b`), [String.raw`a\\b`]);
assert.deepEqual(parseInputMacro(String.raw`(ab)*3`), ["ababab"]);
assert.deepEqual(parseInputMacro(String.raw`((x)*2)*2`), ["xxxx"]);
assert.deepEqual(parseInputMacro(String.raw`(a)*0`), [""]);
assert.deepEqual(parseInputMacro(String.raw`(a\qb)`), ["aqb"]);
assert.throws(() => parseInputMacro(String.raw`\e`), /skip directive/);
assert.deepEqual(parseInputMacroSteps(String.raw`\e\na`), [
  { value: "", messageSkip: true },
  { value: "a", messageSkip: false },
]);
assert.deepEqual(parseInputMacroSteps(String.raw`(x\e)*2`), [
  { value: "x", messageSkip: true },
  { value: "x", messageSkip: true },
  { value: "", messageSkip: false },
]);
assert.deepEqual(parseInputMacroSteps(String.raw`(x\ny\e)*2`), [
  { value: "x", messageSkip: false },
  { value: "y", messageSkip: true },
  { value: "x", messageSkip: false },
  { value: "y", messageSkip: true },
  { value: "", messageSkip: false },
]);
assert.throws(() => parseInputMacro("(a"), /opening parenthesis/);
assert.deepEqual(parseInputMacro("a)"), ["a)"]);
assert.throws(() => parseInputMacro("(a)*"), /repeat count/);
assert.throws(() => parseInputMacro("(a)*1025"), /repeat count/);
assert.throws(() => parseInputMacro("(a)*1024" + "(b)"), /expansion steps/);
assert.throws(() => parseInputMacro(`(${"x".repeat(65)})*1024`), /too long/);
assert.throws(() => parseInputMacro("x".repeat(64 * 1024 + 1)), /too long/);
assert.throws(() => parseInputMacroSteps("x\u0000y"), /reserved/);
assert.equal(parseInputMacro("x\\n".repeat(1023) + "x").length, 1024);
assert.throws(() => parseInputMacro("x\\n".repeat(1024) + "x"), /too many inputs/);

let wait = { kind: "enterKey", timeoutMs: null, acceptInput: true };
const submitted = [];
const result = await runInputMacroSteps(
  [{ value: "a", messageSkip: true }, { value: "b", messageSkip: false }],
  () => wait,
  async value => {
    submitted.push(value);
    wait = value === "a"
      ? { kind: "enterKey", timeoutMs: null, acceptInput: true }
      : value === ""
        ? { kind: submitted.length === 2 ? "anyKey" : "integer", timeoutMs: null, acceptInput: true }
        : null;
  },
  new AbortController().signal,
);
assert.equal(result, "complete");
assert.deepEqual(submitted, ["a", "", "", "b"]);

console.log("input macro ok");
