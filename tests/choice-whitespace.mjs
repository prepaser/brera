import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { build } from "esbuild";

const cases = JSON.parse(await readFile("tests/choice-whitespace-cases.json", "utf8"));
const bundle = await build({
  entryPoints: ["web/runtime/choice.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  write: false,
});
const { splitAutomaticChoices } = await import(
  `data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString("base64")}`,
);

for (const test of cases) {
  const actual = splitAutomaticChoices(test.text).map((part) => ({
    text: part.text,
    ...(part.input === undefined ? {} : { input: part.input.toString() }),
  }));
  assert.deepEqual(actual, test.parts, test.name);
}

console.log("choice whitespace ok");
