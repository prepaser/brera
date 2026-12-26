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

const mixed = new ConsoleModel();
mixed.setWrapOptions(false, false, 4);
mixed.apply([
  { op: "plainText", text: "old" },
  { op: "newline" },
  { op: "button", label: "A", value: { type: "int", value: 1 } },
  { op: "newline" },
  { op: "button", label: "B", value: { type: "int", value: 2 } },
  { op: "newline" },
  { op: "plainText", text: "middle" },
  { op: "newline" },
  { op: "button", label: "C", value: { type: "int", value: 3 } },
  { op: "newline" },
]);
assert.equal(mixed.snapshot().pendingChoices.length, 3);
mixed.apply([{ op: "plainText", text: "new" }, { op: "newline" }]);
mixed.activateChoices(13, true);
assert.deepEqual(mixed.lines.flatMap((line) => line.segments)
  .filter((segment) => segment.input)
  .map((segment) => [segment.text, segment.inputGeneration]), [["B", "13"], ["C", "13"]]);

const division = (label) => ({
  op: "division",
  x: 0, xPx: true, y: 0, yPx: true, width: 100, widthPx: true, height: 100, heightPx: true,
  depth: 0, color: null, relative: false, margin: [], marginPx: [], padding: [], paddingPx: [],
  border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>",
  ops: [{ op: "button", label, value: { type: "int", value: 1 } }, { op: "newline" }],
});
const trimmed = new ConsoleModel();
trimmed.apply([
  division("removed"), { op: "newline" },
  { op: "button", label: "discarded", value: { type: "int", value: 2 } }, { op: "newline" },
  { op: "plainText", text: "kept" }, { op: "newline" },
  division("retained"), { op: "newline" },
]);
const removedDivision = trimmed.lines[0].segments[0].division;
const retainedDivision = trimmed.lines[3].segments[0].division;
trimmed.setWrapOptions(false, false, 2);
trimmed.activateChoices(14, true);
assert.deepEqual(trimmed.lines.map((line) => line.text), ["kept", "retained"]);
assert.equal(removedDivision.lines[0].segments[0].inputGeneration, undefined);
assert.equal(retainedDivision.lines[0].segments[0].inputGeneration, "14");
assert.equal(trimmed.snapshot().pendingChoices.length, 0);

console.log("console line tracking ok");
