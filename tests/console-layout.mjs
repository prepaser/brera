import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/console-layout-test.mjs";
await build({
  entryPoints: ["web/runtime/console-layout.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
});
const { projectConsoleLines } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`,
);

const line = (id, segments) => ({
  id,
  text: segments.map((segment) => segment.text).join(""),
  segments,
  alignment: "LEFT",
  noBreak: false,
  single: false,
  transient: false,
});
const text = (value, extra = {}) => ({ text: value, ...extra });

for (const prefix of [47, 48]) {
  const options = { columns: 49, buttonWrap: false, compatiLinefeedAs1739: false };
  const plain = line(70, [text("0".repeat(prefix) + "界X")]);
  const styled = line(71, [text("0".repeat(prefix)), text("界X", { color: 255 })]);
  assert.deepEqual(projectConsoleLines([styled], options).map(row => row.text),
    projectConsoleLines([plain], options).map(row => row.text));
}
assert.deepEqual(projectConsoleLines([line(72, [text("界X")])], {
  columns: 1, buttonWrap: false, compatiLinefeedAs1739: false,
}).map(row => row.text), ["界", "X"]);

assert.deepEqual(
  projectConsoleLines([line(1, [text("abcdef")])], {
    columns: 3,
    buttonWrap: false,
    compatiLinefeedAs1739: false,
  }).map((row) => row.text),
  ["abc", "def"],
);
const button = line(2, [text("ab"), text("xyz", { input: { type: "int", value: 1n }, buttonGroup: 1 })]);
assert.deepEqual(
  projectConsoleLines([button], {
    columns: 4,
    buttonWrap: true,
    compatiLinefeedAs1739: false,
  }).map((row) => row.text),
  ["ab", "xyz"],
);
assert.deepEqual(
  projectConsoleLines([line(3, [text("ab"), text("wxyz")])], {
    columns: 4,
    buttonWrap: true,
    compatiLinefeedAs1739: true,
  }).map((row) => row.text),
  ["ab", "wxyz"],
);
assert.deepEqual(
  projectConsoleLines([line(6, [text("ab"), text("x", { image: {
    source: "x", height: 1, heightPx: false, width: 2, widthPx: false, y: 0, yPx: false,
  } })])], {
    columns: 3,
    columnWidth: 10,
    buttonWrap: false,
    compatiLinefeedAs1739: false,
    measureSegment: (segment) => segment.image ? 20 : segment.text.length * 10,
  }).map((row) => row.text),
  ["ab", "x"],
);
assert.deepEqual(
  projectConsoleLines([line(7, [text("ab"), text("", { space: { value: -1, pixels: false } }), text("cd")])], {
    columns: 3,
    buttonWrap: false,
    compatiLinefeedAs1739: false,
    measureSegment: (segment) => segment.space?.value ?? segment.text.length,
  }).map((row) => row.text),
  ["abcd"],
);
assert.deepEqual(
  projectConsoleLines([
    line(4, [text("abcdef")]),
    line(5, [text("ghijkl")]),
  ], {
    columns: 3,
    buttonWrap: false,
    compatiLinefeedAs1739: false,
    maxRows: 2,
  }).map((row) => row.text),
  ["ghi", "jkl"],
);

console.log("console layout ok");
