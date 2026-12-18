import assert from "node:assert/strict";
import { build } from "esbuild";

const bundle = await build({
  entryPoints: ["web/runtime/console-model.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  write: false,
});
const { ConsoleModel } = await import(
  `data:text/javascript;base64,${Buffer.from(bundle.outputFiles[0].text).toString("base64")}`,
);

const multiline = new ConsoleModel();
multiline.apply([
  { op: "text", text: "A [1]\nB [2]" },
  { op: "newline" },
]);
multiline.activateChoices(7, true);
assert.deepEqual(multiline.lines.map((line) => line.text), ["A [1]", "B [2]"]);
assert.deepEqual(
  multiline.lines.flatMap((line) => line.segments.map((segment) => segment.input?.value)),
  [1n, 2n],
);
multiline.apply([{ op: "clear", lines: 1 }]);
assert.deepEqual(multiline.lines.map((line) => line.text), ["A [1]"]);
assert.equal(multiline.lines[0].segments[0].inputGeneration, "7");

const plain = new ConsoleModel();
plain.apply([{ op: "plainText", text: "plain one\nplain two" }]);
assert.deepEqual(plain.lines.map((line) => line.text), ["plain one\nplain two"]);
assert.equal(plain.lines[0].segments[0].plain, true);
assert.equal(plain.lines.flatMap((line) => line.segments).some((segment) => segment.input), false);

const restoredSource = new ConsoleModel();
restoredSource.apply([
  { op: "button", label: "pending", value: { type: "int", value: 9 } },
]);
const restored = new ConsoleModel();
restored.restore(restoredSource.snapshot());
restored.activateChoices(11, true);
assert.equal(restored.lines[0].segments[0].inputGeneration, "11");

const evicted = new ConsoleModel();
for (let index = 0; index < 20_001; index += 1) {
  evicted.apply([
    { op: "button", label: `[${index}]`, value: { type: "int", value: index } },
    { op: "newline" },
  ]);
}
assert.equal(evicted.lines.length, 20_000);
evicted.activateChoices(12, true);
assert.equal(evicted.lines[0].text, "[1]");
assert.equal(evicted.lines[0].segments[0].inputGeneration, "12");

console.log("console line tracking ok");
