import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { pathToFileURL } from "node:url";

import { build } from "esbuild";

await mkdir("build/runtime", { recursive: true });
const outfile = "build/runtime/console-model-test.mjs";
await build({
  entryPoints: ["web/runtime/console-model.ts"],
  bundle: true,
  format: "esm",
  platform: "node",
  target: "node22",
  outfile,
});

const { ConsoleModel } = await import(
  `${pathToFileURL(`${process.cwd()}/${outfile}`).href}?${Date.now()}`
);
const model = new ConsoleModel();
const multiline = new ConsoleModel();
multiline.apply([
  { op: "color", rgb: 0xffd166 },
  { op: "text", text: "heading\n\n[  0] next\n[1] other" },
  { op: "newline" },
]);
multiline.activateChoices(1, true);
assert.deepEqual(multiline.lines.map(line => line.text), ["heading", " ", "[  0] next", "[1] other"]);
assert.ok(multiline.lines[0].segments.every(segment => segment.input === undefined));
assert.equal(multiline.lines[1].text, " ");
assert.equal(multiline.lines[2].segments[0].input.value, 0n);
assert.equal(multiline.lines[3].segments[0].input.value, 1n);
assert.equal(multiline.lines[2].segments[0].color, 0xffd166);
multiline.apply([{ op: "clear", lines: 1 }]);
assert.equal(multiline.lines.at(-1).text, "[  0] next");
const restoredMultiline = new ConsoleModel();
restoredMultiline.restore(multiline.snapshot());
assert.deepEqual(restoredMultiline.lines, multiline.lines);
const mismatchedLineText = structuredClone(multiline.snapshot());
mismatchedLineText.history[0].text += " mismatch";
assert.throws(
  () => restoredMultiline.restore(mismatchedLineText),
  /invalid console line/,
);
const normalLineMarkedTemporary = structuredClone(multiline.snapshot());
normalLineMarkedTemporary.temporaryLineId = normalLineMarkedTemporary.history[0].id;
assert.throws(
  () => restoredMultiline.restore(normalLineMarkedTemporary),
  /invalid console snapshot/,
);
const temporaryModel = new ConsoleModel();
temporaryModel.apply([{ op: "reuse", text: "temporary" }]);
const temporarySnapshot = temporaryModel.snapshot();
assert.equal(temporarySnapshot.history[0].transient, true);
const restoredTemporary = new ConsoleModel();
restoredTemporary.restore(temporarySnapshot);
restoredTemporary.apply([{ op: "reuse", text: "replacement" }]);
assert.deepEqual(restoredTemporary.lines.map((line) => line.text), ["replacement"]);
const newlineOnly = new ConsoleModel();
newlineOnly.apply([{ op: "text", text: "\n\n" }]);
assert.deepEqual(newlineOnly.lines.map(line => line.text), [" ", " "]);
const displayPending = new ConsoleModel();
displayPending.apply([
  { op: "plainText", text: "committed" },
  { op: "newline" },
  { op: "plainText", text: "pending" },
]);
assert.equal(displayPending.displayLine(0), "committed");
assert.equal(displayPending.displayLine(1), "");
assert.equal(displayPending.committedDisplayLogText(), "committed\r\n");
assert.equal(displayPending.displayLogText(), "committed\r\npending\r\n");
const cachedDisplay = new ConsoleModel();
let measures = 0;
const measure = {
  columnWidth: 1,
  version: 0,
  measureSegment: (segment) => { measures += 1; return segment.text.length; },
  refresh() { this.version += 1; },
};
cachedDisplay.setColumns(3);
cachedDisplay.setLayoutMeasure(measure);
cachedDisplay.apply([{ op: "plainText", text: "abcdef" }, { op: "newline" }]);
assert.equal(cachedDisplay.displayLine(0), "abc");
const firstMeasures = measures;
assert.equal(cachedDisplay.displayLine(1), "def");
assert.equal(measures, firstMeasures, "unchanged display queries reuse the projection");
cachedDisplay.apply([{ op: "plainText", text: "pending" }, { op: "color", rgb: 0xff0000 }]);
assert.equal(cachedDisplay.displayLine(0), "abc");
assert.equal(measures, firstMeasures, "open-buffer and style updates retain committed projection");
cachedDisplay.activateChoices(1, true);
assert.equal(cachedDisplay.displayLine(0), "abc");
assert.equal(measures, firstMeasures, "choice activation retains committed projection");
cachedDisplay.popPrintingHtml();
measure.columnWidth = 2;
measure.version += 1;
assert.equal(cachedDisplay.displayLine(0), "abcdef", "new measurements and column widths invalidate the projection");
cachedDisplay.setColumns(2);
assert.equal(cachedDisplay.displayLine(0), "abcd");
cachedDisplay.setWrapOptions(false, false, 1);
assert.equal(cachedDisplay.displayLine(0), "ef");
cachedDisplay.apply([{ op: "plainText", text: "new" }, { op: "newline" }]);
assert.equal(cachedDisplay.displayLine(0), "new");
const cachedSnapshot = cachedDisplay.snapshot();
cachedDisplay.apply([{ op: "clear", lines: 1 }]);
assert.equal(cachedDisplay.displayLine(0), "");
cachedDisplay.restore(cachedSnapshot);
assert.equal(cachedDisplay.displayLine(0), "new");
cachedDisplay.reset();
assert.equal(cachedDisplay.displayLine(0), "");
model.setColumns(10);
assert.equal(model.expandRule("-="), "-=-=-=-=-=");
assert.equal(model.expandRule("界-"), "界-界-界-");
assert.equal(model.expandRule("e\u0301"), "e\u0301".repeat(10));

model.apply([{ op: "rule", pattern: "界-" }]);
assert.equal(model.lines[0]?.text, model.expandRule("界-"));

const surfaceModel = new ConsoleModel();
surfaceModel.apply([{ op: "surfaceBackground", rgb: 0x010203 }]);
assert.equal(surfaceModel.surfaceBackground, 0x010203);
const restoredSurface = new ConsoleModel();
restoredSurface.restore(surfaceModel.snapshot());
assert.equal(restoredSurface.surfaceBackground, 0x010203);

const pendingModel = new ConsoleModel();
pendingModel.apply([{ op: "button", label: "pending", value: { type: "int", value: 7 } }]);
const restoredPending = new ConsoleModel();
restoredPending.restore(pendingModel.snapshot());
restoredPending.activateChoices(9, true);
assert.equal(restoredPending.lines[0]?.segments[0]?.inputGeneration, "9");
const wireRestoredPending = new ConsoleModel();
wireRestoredPending.restore(JSON.parse(JSON.stringify(pendingModel.snapshot())));
wireRestoredPending.activateChoices(10, true);
assert.equal(wireRestoredPending.lines[0]?.segments[0]?.inputGeneration, "10", "serialized pending choices must be recovered from retained segments");
const stableSnapshot = restoredPending.snapshot();
for (const invalid of [
  { ...stableSnapshot, nextButtonGroup: -1 },
  { ...stableSnapshot, nextButtonGroup: undefined },
  { ...stableSnapshot, maxLog: undefined },
  { ...stableSnapshot, buttonGroup: { id: 1 } },
  { ...stableSnapshot, buttonGroup: { id: 0, value: { type: "int", value: 1 } } },
  { ...stableSnapshot, choiceInputContext: true },
]) assert.throws(() => restoredPending.restore(invalid), /invalid console snapshot/);
const invalidGroup = structuredClone(stableSnapshot);
invalidGroup.open[0].buttonGroup = -1;
assert.throws(() => restoredPending.restore(invalidGroup), /invalid console segment/);
assert.throws(
  () => restoredPending.restore({ ...stableSnapshot, history: null }),
  /invalid console snapshot/,
);
const invalidSegment = structuredClone(stableSnapshot);
invalidSegment.open[0].font = null;
assert.throws(
  () => restoredPending.restore(invalidSegment),
  /invalid console segment/,
);
const division = (segments) => ({
  x: { value: 0, pixels: false },
  y: { value: 0, pixels: false },
  width: { value: 100, pixels: false },
  height: { value: 100, pixels: false },
  depth: 0,
  relative: true,
  margin: [],
  padding: [],
  border: [],
  radius: [],
  borderColors: [],
  head: "<div>",
  lines: [{ id: 1, text: "", segments, alignment: "LEFT", noBreak: false, single: false, transient: false }],
});
const cyclicDivision = structuredClone(stableSnapshot);
const cyclicSegment = cyclicDivision.open[0];
cyclicSegment.division = division([cyclicSegment]);
assert.throws(
  () => restoredPending.restore(cyclicDivision),
  /invalid console segment/,
);
const deepDivision = structuredClone(stableSnapshot);
let nestedSegment = deepDivision.open[0];
for (let index = 0; index < 32; index += 1) {
  const child = { text: "" };
  nestedSegment.division = division([child]);
  nestedSegment = child;
}
assert.throws(
  () => restoredPending.restore(deepDivision),
  /invalid console segment/,
);
const excessiveNodes = structuredClone(stableSnapshot);
excessiveNodes.open = Array.from({ length: 200_001 }, () => ({ text: "" }));
assert.throws(
  () => restoredPending.restore(excessiveNodes),
  /node limit/,
);
const excessiveText = structuredClone(stableSnapshot);
excessiveText.open[0].text = "x".repeat(16 * 1024 * 1024 + 1);
assert.throws(
  () => restoredPending.restore(excessiveText),
  /text limit/,
);
assert.deepEqual(restoredPending.snapshot(), stableSnapshot);

const largeModel = new ConsoleModel();
largeModel.apply([
  { op: "plainText", text: "h".repeat(3 * 1024 * 1024) },
  { op: "newline" },
  { op: "button", label: "o".repeat(7 * 1024 * 1024), value: { type: "int", value: 1 } },
  { op: "htmlIsland", ops: [{ op: "plainText", text: "i".repeat(2 * 1024 * 1024) }, { op: "newline" }] },
  { op: "font", name: "f".repeat(17 * 1024 * 1024) },
]);
const largeSnapshot = largeModel.snapshot();
const largeRestored = new ConsoleModel();
largeRestored.restore(largeSnapshot);
assert.deepEqual(largeRestored.snapshot(), largeSnapshot);
largeModel.activateChoices(123456, true);
const activeSnapshot = largeModel.snapshot();
largeRestored.restore(activeSnapshot);
assert.deepEqual(largeRestored.snapshot(), activeSnapshot);

const manySegments = new ConsoleModel();
const segmentOps = [];
for (let index = 0; index < 100_000; index += 1) {
  segmentOps.push({ op: "color", rgb: index % 2 }, { op: "plainText", text: "x" });
}
manySegments.apply(segmentOps);
const manySnapshot = manySegments.snapshot();
assert.equal(manySnapshot.open.length, 100_000);
const manyRestored = new ConsoleModel();
manyRestored.restore(manySnapshot);
assert.deepEqual(manyRestored.snapshot(), manySnapshot);

const generationBudget = new ConsoleModel();
generationBudget.apply([{ op: "button", label: "x".repeat(8 * 1024 * 1024), value: { type: "int", value: 1 } }]);
generationBudget.activateChoices(123456, true);
const generationSnapshot = generationBudget.snapshot();
const generationRestored = new ConsoleModel();
generationRestored.restore(generationSnapshot);
assert.deepEqual(generationRestored.snapshot(), generationSnapshot);


const identitySource = new ConsoleModel();
identitySource.apply([
  { op: "text", text: "first" },
  { op: "newline" },
  { op: "text", text: "second" },
  { op: "newline" },
]);
const identitySnapshot = identitySource.snapshot();
for (const id of [0, -1]) {
  const reservedLineId = structuredClone(identitySnapshot);
  reservedLineId.history[0].id = id;
  assert.throws(() => restoredPending.restore(reservedLineId), /invalid console snapshot/);
}
const duplicateLineId = structuredClone(identitySnapshot);
duplicateLineId.history[1].id = duplicateLineId.history[0].id;
assert.throws(
  () => restoredPending.restore(duplicateLineId),
  /invalid console snapshot/,
);
const collidingNextId = structuredClone(identitySnapshot);
collidingNextId.nextId = collidingNextId.history.at(-1).id;
assert.throws(
  () => restoredPending.restore(collidingNextId),
  /invalid console snapshot/,
);
const scopedDivision = structuredClone(identitySnapshot);
const childLine = {
  id: 1,
  text: "child",
  segments: [{ text: "child" }],
  alignment: "LEFT",
  noBreak: false,
  single: false,
  transient: false,
};
const childDivision = {
  x: { value: 0, pixels: false },
  y: { value: 0, pixels: false },
  width: { value: 100, pixels: false },
  height: { value: 100, pixels: false },
  depth: 0,
  relative: true,
  margin: [],
  padding: [],
  border: [],
  radius: [],
  borderColors: [],
  head: "<div>",
  lines: [childLine],
};
scopedDivision.open = [
  { text: "child", division: childDivision },
  { text: "child", division: structuredClone(childDivision) },
];
scopedDivision.island = structuredClone(identitySnapshot);
assert.doesNotThrow(() => restoredPending.restore(scopedDivision));

const retryModel = new ConsoleModel();
const buttonLine = (label, value) => [
  { op: "button", label, value: { type: "int", value } },
  { op: "newline" },
];
retryModel.apply(buttonLine("old menu", 1));
retryModel.activateChoices(4, true, "integer:old");
retryModel.apply(buttonLine("current menu", 2));
retryModel.activateChoices(5, true, "integer:current");
retryModel.suspendChoices();
assert.equal(retryModel.choicesClickable, false);
retryModel.apply([{ op: "text", text: "9999" }, { op: "newline" }, { op: "reuse", text: "Invalid" }]);
const restoredRetry = new ConsoleModel();
restoredRetry.restore(retryModel.snapshot());
restoredRetry.activateChoices(3, true, "integer:current");
assert.deepEqual(restoredRetry.lines.flatMap(line => line.segments)
  .filter(segment => segment.input).map(segment => segment.inputGeneration), ["0", "3"]);
assert.equal(restoredRetry.choicesClickable, true);
restoredRetry.suspendChoices();
restoredRetry.activateChoices(4, true, "integer:current");
assert.notEqual(restoredRetry.lines[0].segments[0].inputGeneration, restoredRetry.activeChoiceGeneration, "reusing a generation after restore must not enable a historical choice");
assert.equal(restoredRetry.lines[1].segments[0].inputGeneration, "4", "a silent retry must preserve current choices");
restoredRetry.suspendChoices();
restoredRetry.apply([{ op: "text", text: "9999" }, { op: "newline" }, { op: "clear", lines: 1 }]);
restoredRetry.activateChoices(5, true, "integer:current");
assert.equal(restoredRetry.lines[1].segments[0].inputGeneration, "5", "CLEARLINE alone must not disable the menu");
restoredRetry.suspendChoices();
restoredRetry.activateChoices(6, true, "integer:next");
assert.equal(restoredRetry.lines[1].segments[0].inputGeneration, "5", "a different INPUT site must not revive old choices");
restoredRetry.suspendChoices();
restoredRetry.apply([{ op: "reuse", text: "Invalid again" }]);
restoredRetry.activateChoices(7, true, "string:next");
assert.equal(restoredRetry.lines[1].segments[0].inputGeneration, "5", "different input kinds must not reuse choices");
restoredRetry.suspendChoices();
restoredRetry.apply([{ op: "reuse", text: "Invalid" }, ...buttonLine("new menu", 3)]);
restoredRetry.activateChoices(8, true, "string:next");
assert.equal(restoredRetry.lines[1].segments[0].inputGeneration, "5");
assert.equal(restoredRetry.lines.at(-1).segments[0].inputGeneration, "8");

const islandRetry = new ConsoleModel();
islandRetry.apply([{ op: "htmlIsland", ops: buttonLine("island menu", 1) }]);
islandRetry.activateChoices(1, true, "integer:menu");
islandRetry.suspendChoices();
islandRetry.apply([{ op: "htmlIsland", ops: [{ op: "reuse", text: "Invalid" }] }]);
islandRetry.activateChoices(2, true, "integer:menu");
assert.equal(islandRetry.islandLines[0].segments[0].inputGeneration, "2");
islandRetry.suspendChoices();
islandRetry.apply([{ op: "reuse", text: "Invalid" }, { op: "htmlIsland", ops: [{ op: "text", text: "[2] new island menu" }] }]);
islandRetry.activateChoices(3, true, "integer:menu");
assert.equal(islandRetry.islandLines[0].segments[0].inputGeneration, "2");
assert.equal(islandRetry.islandLines.at(-1).segments[0].inputGeneration, "3");

const brokenMenu = new ConsoleModel();
brokenMenu.apply(buttonLine("old", 1));
brokenMenu.activateChoices(1, true, "integer:menu");
brokenMenu.suspendChoices();
brokenMenu.apply([{ op: "text", text: "[2] pending" }, { op: "htmlIsland", ops: buttonLine("island pending", 3) }, { op: "breakButton" }]);
brokenMenu.activateChoices(2, true, "integer:menu");
assert.deepEqual(brokenMenu.lines.flatMap(line => line.segments).filter(segment => segment.input)
  .map(segment => segment.inputGeneration), ["1", "0"]);
assert.equal(brokenMenu.islandLines[0].segments[0].inputGeneration, "0");
brokenMenu.apply(buttonLine("new", 4));
brokenMenu.activateChoices(3, true, "integer:menu");
assert.equal(brokenMenu.lines.at(-1).segments.at(-1).inputGeneration, "3");

model.apply([
  {
    op: "image",
    source: "face",
    buttonSource: null,
    mappingSource: null,
    height: 100,
    heightPx: false,
    width: 0,
    widthPx: false,
    y: 0,
    yPx: false,
    alt: "<img src='face' height='100'>",
    value: null,
  },
  { op: "space", width: 50, widthPx: false },
  {
    op: "rectangle",
    x: 0,
    xPx: false,
    y: 0,
    yPx: false,
    width: 100,
    widthPx: false,
    height: 100,
    heightPx: false,
    color: 0xffffff,
    buttonColor: 0x00ff00,
    alt: "<shape type='rect' param='100'>",
    value: null,
  },
]);
assert.equal(
  model.lines.at(-1)?.text,
  "<img src='face' height='100'><shape type='rect' param='100'>",
);
assert.equal(model.lines.at(-1)?.segments[0]?.image?.source, "face");
assert.deepEqual(model.lines.at(-1)?.segments[1]?.space, {
  value: 50,
  pixels: false,
});
assert.equal(model.lines.at(-1)?.segments[2]?.rectangle?.color, 0xffffff);

const htmlModel = new ConsoleModel();
htmlModel.apply([
  { op: "noBreak", enabled: true },
  { op: "color", rgb: 0xff00aa },
  { op: "style", bits: 3 },
  { op: "button", label: "A&B", value: { type: "int", value: 7 } },
  { op: "noBreak", enabled: false },
  { op: "newline" },
  { op: "color", rgb: null },
  { op: "style", bits: 0 },
  { op: "text", text: "C<'" },
]);
assert.equal(
  htmlModel.htmlLine(0),
  "<p align='left'><nobr><button value='7'><font color='#FF00AA'><i><b>A&amp;B</b></i></font></button></nobr></p>",
);
assert.equal(htmlModel.lines[0]?.noBreak, true);
assert.equal(htmlModel.htmlLine(1), "");
assert.equal(htmlModel.htmlLine(-1), "");
assert.equal(htmlModel.popPrintingHtml(), "C&lt;&apos;");
assert.equal(htmlModel.popPrintingHtml(), "");
assert.equal(htmlModel.lines.length, 1);

const richHtmlModel = new ConsoleModel();
richHtmlModel.apply([
  {
    op: "tooltip",
    content: "help",
    image: false,
    custom: false,
    foreground: 0xffffff,
    background: 0,
    delay: 0,
    duration: 0,
    font: "",
    fontSize: 16n,
    format: 0,
  },
  { op: "position", x: 20 },
  { op: "text", text: "tip" },
  {
    op: "tooltip",
    content: null,
    image: false,
    custom: false,
    foreground: 0xffffff,
    background: 0,
    delay: 0,
    duration: 0,
    font: "",
    fontSize: 16n,
    format: 0,
  },
  { op: "position", x: null },
  {
    op: "image",
    source: "face",
    buttonSource: null,
    mappingSource: null,
    height: 100,
    heightPx: false,
    width: 0,
    widthPx: false,
    y: 0,
    yPx: false,
    alt: "<img src='face' height='100'>",
    value: null,
  },
  { op: "space", width: 50, widthPx: false },
  {
    op: "division",
    x: 0,
    xPx: false,
    y: 0,
    yPx: false,
    width: 100,
    widthPx: false,
    height: 100,
    heightPx: false,
    depth: 0,
    color: null,
    relative: true,
    margin: [],
    marginPx: [],
    padding: [],
    paddingPx: [],
    border: [],
    borderPx: [],
    radius: [],
    radiusPx: [],
    borderColors: [],
    head: "<div width='100' height='100'>",
    ops: [{ op: "text", text: "child" }],
  },
  { op: "newline" },
]);
assert.equal(
  richHtmlModel.htmlLine(0),
  "<p align='left'><nobr><nonbutton title='help' pos='20'>tip</nonbutton><img src='face' height='100'><shape type='space' param='50'><div width='100' height='100'>child\r\n</div></nobr></p>",
);

const richPopModel = new ConsoleModel();
richPopModel.apply([
  { op: "style", bits: 1 },
  { op: "text", text: "open" },
  { op: "style", bits: 0 },
  { op: "position", x: 30 },
  { op: "text", text: "tail" },
]);
assert.equal(
  richPopModel.popPrintingHtml(),
  "<b>open</b><nonbutton pos='30'>tail</nonbutton>",
);
assert.equal(richPopModel.lines.length, 0);

const islandModel = new ConsoleModel();
islandModel.apply([
  {
    op: "htmlIsland",
    ops: [
      { op: "color", rgb: 0xff00aa },
      { op: "text", text: "first" },
      { op: "button", label: "pick", value: { type: "int", value: 7 } },
    ],
  },
  { op: "text", text: "scrollback" },
  { op: "newline" },
  { op: "htmlIsland", ops: [{ op: "text", text: "second" }] },
]);
islandModel.activateChoices(3, true);
assert.deepEqual(
  islandModel.islandLines.map((line) => line.text),
  ["firstpick", "second"],
);
assert.deepEqual(
  islandModel.lines.map((line) => line.text),
  ["scrollback"],
);
assert.equal(islandModel.islandLines[0].segments[1].inputGeneration, "3");
islandModel.apply([{ op: "htmlIslandClear" }]);
assert.equal(islandModel.islandLines.length, 0);
assert.equal(islandModel.lines.length, 1);

const rewriteModel = new ConsoleModel();
rewriteModel.apply([
  { op: "text", text: "first" },
  { op: "newline" },
  { op: "text", text: "second" },
  { op: "newline" },
  { op: "text", text: "open" },
  { op: "clear", lines: 1 },
]);
assert.deepEqual(
  rewriteModel.lines.map((line) => line.text),
  ["first", "open"],
);
rewriteModel.apply([{ op: "reuse", text: "replacement" }]);
assert.deepEqual(
  rewriteModel.lines.map((line) => line.text),
  ["first", "open", "replacement"],
);
rewriteModel.apply([{ op: "reuse", text: "new replacement" }]);
assert.deepEqual(
  rewriteModel.lines.map((line) => line.text),
  ["first", "open", "new replacement"],
);
rewriteModel.apply([
  { op: "text", text: "permanent" },
  { op: "newline" },
]);
assert.deepEqual(
  rewriteModel.lines.map((line) => line.text),
  ["first", "open", "permanent"],
);
assert.equal(rewriteModel.logText(), "first\r\nopen\r\npermanent\r\n");

const reuseOpenModel = new ConsoleModel();
reuseOpenModel.apply([
  { op: "text", text: "before" },
  { op: "reuse", text: "temporary" },
]);
assert.deepEqual(reuseOpenModel.lines.map((line) => line.text), ["before", "temporary"]);

const clearOpenModel = new ConsoleModel();
clearOpenModel.apply([
  { op: "text", text: "history" },
  { op: "newline" },
  { op: "text", text: "before" },
  { op: "clear", lines: 1 },
  { op: "text", text: "after" },
  { op: "newline" },
]);
assert.deepEqual(clearOpenModel.lines.map((line) => line.text), ["beforeafter"]);

const clearOpenChoiceModel = new ConsoleModel();
clearOpenChoiceModel.apply([
  { op: "text", text: "history" },
  { op: "newline" },
  { op: "text", text: "[7] pending" },
  { op: "clear", lines: 1 },
]);
clearOpenChoiceModel.activateChoices(7, true);
assert.equal(clearOpenChoiceModel.lines.at(-1).segments[0].inputGeneration, "7");

const logModel = new ConsoleModel();
logModel.apply([
  { op: "text", text: "committed" },
  { op: "newline" },
  { op: "text", text: "open" },
]);
assert.equal(logModel.logText(), "committed\r\nopen\r\n");
logModel.systemLine("*** Log file written ***");
assert.equal(logModel.logText(), "committed\r\nopen\r\n*** Log file written ***\r\n");

const ruleModel = new ConsoleModel();
ruleModel.setColumns(5);
ruleModel.apply([
  { op: "style", bits: 1 },
  { op: "text", text: "A" },
  { op: "rule", pattern: "界-" },
  { op: "text", text: "B" },
  { op: "newline" },
]);
assert.deepEqual(
  ruleModel.lines.map((line) => line.text),
  ["A界-界", "B"],
);
assert.equal(ruleModel.lines[0].segments[0].style, 1);
assert.equal(ruleModel.lines[0].segments[1].style, undefined);
assert.equal(ruleModel.lines[1].segments[0].style, 1);

const redrawModel = new ConsoleModel();
assert.equal(redrawModel.apply([{ op: "text", text: "visible" }]), true);
assert.equal(redrawModel.apply([{ op: "redraw", mode: 0 }]), false);
assert.equal(redrawModel.redrawEnabled, false);
assert.equal(redrawModel.apply([{ op: "text", text: " deferred" }]), false);
assert.equal(redrawModel.lines[0].text, "visible deferred");
assert.equal(redrawModel.apply([{ op: "redraw", mode: 2 }]), true);
assert.equal(redrawModel.redrawForced, true);
assert.equal(redrawModel.apply([{ op: "text", text: " hidden again" }]), false);
assert.equal(redrawModel.redrawForced, false);
assert.equal(redrawModel.apply([{ op: "redraw", mode: 3 }]), true);
assert.equal(redrawModel.redrawEnabled, true);
assert.equal(redrawModel.redrawForced, true);
assert.equal(redrawModel.lines[0].text, "visible deferred hidden again");

const redrawBoundary = new ConsoleModel();
const boundaryFrames = [];
redrawBoundary.apply([
  { op: "text", text: "before" },
  { op: "redraw", mode: 0 },
  { op: "text", text: "hidden" },
  { op: "redraw", mode: 2 },
  { op: "text", text: "later" },
], () => boundaryFrames.push(redrawBoundary.lines));
assert.deepEqual(boundaryFrames.map(lines => lines.map(line => line.text).join("")), ["before", "beforehidden"]);
assert.equal(boundaryFrames[0][0].segments[0].text, "before");
assert.equal(boundaryFrames[1][0].segments.map(segment => segment.text).join(""), "beforehidden");
assert.equal(redrawBoundary.lines[0].text, "beforehiddenlater");
assert.equal(redrawBoundary.apply([{ op: "htmlIsland", ops: [{ op: "text", text: "island" }] }]), false);
assert.equal(redrawBoundary.apply([{ op: "htmlIslandClear" }]), false);
assert.equal(redrawBoundary.redrawForced, false);

const automaticModel = new ConsoleModel();
automaticModel.apply([
  { op: "color", rgb: 0xff00aa },
  { op: "text", text: "[1] Fi" },
  { op: "color", rgb: 0x00ffaa },
  { op: "text", text: "rst  [2] Second" },
]);
automaticModel.activateChoices(9, true);
assert.deepEqual(
  automaticModel.lines[0].segments
    .filter((segment) => segment.input !== undefined)
    .map((segment) => [segment.text, segment.input.value, segment.inputGeneration]),
  [
    ["[1] Fi", 1n, "9"],
    ["rst  ", 1n, "9"],
    ["[2] Second", 2n, "9"],
  ],
);
assert.equal(automaticModel.lines[0].segments[0].color, 0xff00aa);
assert.equal(automaticModel.lines[0].segments[1].color, 0x00ffaa);
const automaticChoiceSegments = automaticModel.lines[0].segments.filter((segment) => segment.input !== undefined);
assert.equal(automaticChoiceSegments[0].buttonGroup, automaticChoiceSegments[1].buttonGroup);
assert.notEqual(automaticChoiceSegments[1].buttonGroup, automaticChoiceSegments[2].buttonGroup);
const automaticGroupIds = automaticChoiceSegments.map((segment) => segment.buttonGroup);
automaticModel.activateChoices(10, true);
assert.deepEqual(
  automaticModel.lines[0].segments
    .filter((segment) => segment.input !== undefined)
    .map((segment) => segment.buttonGroup),
  automaticGroupIds,
);

const sameValueModel = new ConsoleModel();
sameValueModel.apply([{ op: "text", text: "[1] first  [1] second" }, { op: "newline" }]);
sameValueModel.activateChoices(1, true);
const sameValueGroups = sameValueModel.lines[0].segments
  .filter((segment) => segment.input !== undefined)
  .map((segment) => segment.buttonGroup);
assert.equal(sameValueGroups.length, 2);
assert.notEqual(sameValueGroups[0], sameValueGroups[1]);

const batchModel = new ConsoleModel();
batchModel.apply([{ op: "text", text: "[3] Thi" }]);
batchModel.apply([{ op: "color", rgb: 0xabcdef }, { op: "font", name: "serif" }, { op: "style", bits: 3 }, { op: "text", text: "rd" }, { op: "newline" }]);
batchModel.activateChoices(1, true);
const batchGroups = batchModel.lines[0].segments
  .filter((segment) => segment.input !== undefined)
  .map((segment) => segment.buttonGroup);
assert.equal(batchGroups.length, 2);
assert.equal(batchGroups[0], batchGroups[1]);
assert.equal(batchModel.lines[0].segments[1].font, "serif");
assert.equal(batchModel.lines[0].segments[1].style, 3);

const groupedSnapshot = automaticModel.snapshot();
const groupedRestored = new ConsoleModel();
groupedRestored.restore(groupedSnapshot);
assert.deepEqual(
  groupedRestored.lines[0].segments
    .filter((segment) => segment.input !== undefined)
    .map((segment) => segment.buttonGroup),
  automaticGroupIds,
);
groupedRestored.apply([{ op: "text", text: "[9] new" }, { op: "newline" }]);
groupedRestored.activateChoices(11, true);
const newGroup = groupedRestored.lines.at(-1).segments.find((segment) => segment.text === "[9] new")?.buttonGroup;
assert.ok(newGroup >= groupedSnapshot.nextButtonGroup);

automaticModel.apply([{ op: "text", text: "  [3] Third" }]);
automaticModel.activateChoices(10, true);
assert.deepEqual(
  automaticModel.lines[0].segments
    .filter((segment) => segment.input !== undefined)
    .map((segment) => [segment.input.value, segment.inputGeneration]),
  [
    [1n, "9"],
    [1n, "9"],
    [2n, "9"],
    [3n, "10"],
  ],
);

const plainModel = new ConsoleModel();
plainModel.apply([
  { op: "text", text: "[1] automatic" },
  { op: "plainText", text: "[2] plain" },
  { op: "text", text: "[3] automatic" },
  { op: "newline" },
]);
plainModel.activateChoices(10, true);
assert.deepEqual(
  plainModel.lines[0].segments
    .filter((segment) => segment.input !== undefined)
    .map((segment) => segment.input.value),
  [1n, 3n],
);
assert.equal(
  plainModel.lines[0].segments.find((segment) => segment.text === "[2] plain")?.input,
  undefined,
);
assert.equal(
  plainModel.lines[0].segments.find((segment) => segment.text === "[2] plain")?.buttonGroup,
  undefined,
);
const plainAutomaticGroups = plainModel.lines[0].segments
  .filter((segment) => segment.input !== undefined)
  .map((segment) => segment.buttonGroup);
assert.notEqual(plainAutomaticGroups[0], plainAutomaticGroups[1]);

const explicitGroupModel = new ConsoleModel();
explicitGroupModel.apply([
  { op: "buttonGroup", value: { type: "int", value: 4 } },
  { op: "button", label: "A", value: { type: "int", value: 4 } },
  { op: "button", label: "B", value: { type: "int", value: 4 } },
  { op: "buttonGroup", value: null },
  { op: "newline" },
]);
const explicitGroups = explicitGroupModel.lines[0].segments
  .filter((segment) => segment.input !== undefined)
  .map((segment) => segment.buttonGroup);
assert.equal(explicitGroups.length, 2);
assert.equal(explicitGroups[0], explicitGroups[1]);

const malformedChoiceModel = new ConsoleModel();
malformedChoiceModel.apply([
  { op: "text", text: "[1] broken [" },
  { op: "newline" },
]);
malformedChoiceModel.activateChoices(11, true);
assert.equal(
  malformedChoiceModel.lines[0].segments.some((segment) => segment.input !== undefined),
  false,
);

const restoredModel = new ConsoleModel();
restoredModel.restore(automaticModel.snapshot());
const expectedLines = automaticModel.lines;
for (const segment of expectedLines[0].segments) {
  if (segment.inputGeneration === "9") segment.inputGeneration = "0";
}
assert.deepEqual(restoredModel.lines, expectedLines);
assert.equal(restoredModel.activeChoiceGeneration, "10");
assert.equal(restoredModel.choicesClickable, true);
restoredModel.apply([{ op: "text", text: " tail" }, { op: "newline" }]);
assert.equal(restoredModel.lines.at(-1)?.text.endsWith(" tail"), true);

const divisionChoiceModel = new ConsoleModel();
divisionChoiceModel.apply([
  {
    op: "division",
    x: 0,
    xPx: false,
    y: 0,
    yPx: false,
    width: 100,
    widthPx: false,
    height: 100,
    heightPx: false,
    depth: 0,
    color: null,
    relative: true,
    margin: [],
    marginPx: [],
    padding: [],
    paddingPx: [],
    border: [],
    borderPx: [],
    radius: [],
    radiusPx: [],
    borderColors: [],
    head: "<div>",
    ops: [{ op: "button", label: "nested", value: { type: "int", value: 1 } }],
  },
]);
const restoredDivisionChoiceModel = new ConsoleModel();
restoredDivisionChoiceModel.restore(divisionChoiceModel.snapshot());
restoredDivisionChoiceModel.activateChoices(12, true);
assert.equal(
  restoredDivisionChoiceModel.lines[0]?.segments[0]?.division?.lines[0]?.segments[0]
    ?.inputGeneration,
  "12",
);
assert.equal(divisionChoiceModel.popPrintingHtml(), "<div><button value='1'>nested</button>\r\n</div>");
assert.equal(divisionChoiceModel.snapshot().open.length, 0);
const mismatchedDivisionText = structuredClone(restoredDivisionChoiceModel.snapshot());
mismatchedDivisionText.open[0].text += " mismatch";
assert.throws(
  () => restoredDivisionChoiceModel.restore(mismatchedDivisionText),
  /invalid console segment/,
);

const boundedHistoryModel = new ConsoleModel();
boundedHistoryModel.apply([
  { op: "button", label: "evicted", value: { type: "int", value: 1 } },
  { op: "newline" },
]);
for (let index = 0; index < 20_000; index += 1) {
  boundedHistoryModel.apply([
    { op: "text", text: String(index) },
    { op: "newline" },
  ]);
}
boundedHistoryModel.activateChoices(13, true);
assert.equal(boundedHistoryModel.lines.length, 20_000);
assert.equal(boundedHistoryModel.lines[0]?.text, "0");
assert.equal(boundedHistoryModel.snapshot().pendingChoices.length, 0);
const oversizedSnapshot = boundedHistoryModel.snapshot();
oversizedSnapshot.history = Array.from({ length: 20_001 }, (_, id) => ({
  id: id + 1,
  text: String(id),
  segments: [{ text: String(id) }],
  alignment: "LEFT",
  noBreak: false,
  single: false,
  transient: false,
}));
const boundedRestoreModel = new ConsoleModel();
boundedRestoreModel.restore(oversizedSnapshot);
assert.equal(boundedRestoreModel.lines.length, 20_000);
assert.equal(boundedRestoreModel.lines[0]?.text, "1");

const maxLogModel = new ConsoleModel();
maxLogModel.setWrapOptions(false, false, 2);
maxLogModel.apply([
  { op: "text", text: "one\ntwo\nthree" },
  { op: "newline" },
]);
assert.deepEqual(maxLogModel.lines.map((line) => line.text), ["two", "three"]);
assert.equal(maxLogModel.logText(), "two\r\nthree\r\n");
assert.equal(maxLogModel.snapshot().history.length, 2);

const wrappedMaxLogModel = new ConsoleModel();
wrappedMaxLogModel.setColumns(3);
wrappedMaxLogModel.setWrapOptions(false, false, 2);
wrappedMaxLogModel.apply([{ op: "text", text: "abcdef\nx\n" }]);
assert.deepEqual(wrappedMaxLogModel.physicalLines.map((line) => line.text), ["def", "x"]);
assert.equal(wrappedMaxLogModel.logText(), "abcdef\r\nx\r\n");
assert.equal(wrappedMaxLogModel.displayLogText(), "def\r\nx\r\n");
assert.equal(wrappedMaxLogModel.htmlLine(0), "<p align='left'><nobr>x</nobr></p>");
assert.equal(wrappedMaxLogModel.htmlLine(1), "<p align='left'><nobr>def</nobr></p>");
assert.equal(wrappedMaxLogModel.htmlLine(2), "");
const openDisplayModel = new ConsoleModel();
openDisplayModel.setColumns(3);
openDisplayModel.setWrapOptions(false, false, 4);
openDisplayModel.apply([
  { op: "text", text: "committed" },
  { op: "newline" },
  { op: "text", text: "open" },
]);
assert.equal(openDisplayModel.displayLogText(), "mit\r\nted\r\nope\r\nn\r\n");
assert.equal(openDisplayModel.committedDisplayLogText(), "com\r\nmit\r\nted\r\n");
const limitedLogModel = new ConsoleModel();
limitedLogModel.setWrapOptions(false, false, 2);
limitedLogModel.apply([{ op: "text", text: "one\ntwo\npending" }]);
assert.equal(limitedLogModel.committedDisplayLogText(), "one\r\ntwo\r\n");
assert.equal(limitedLogModel.displayLogText(), "two\r\npending\r\n");
limitedLogModel.apply([{ op: "newline" }]);
assert.equal(limitedLogModel.committedDisplayLogText(), "two\r\npending\r\n");

const cachedHtml = new ConsoleModel();
let htmlMeasures = 0;
const htmlMeasure = {
  columnWidth: 1,
  version: 0,
  measureSegment: (segment) => { htmlMeasures += 1; return segment.text.length; },
  refresh() { this.version += 1; },
};
cachedHtml.setColumns(3);
cachedHtml.setWrapOptions(false, false, 4);
cachedHtml.setLayoutMeasure(htmlMeasure);
cachedHtml.apply([{ op: "text", text: "abcdef\nxy\nz\n" }]);
assert.equal(cachedHtml.htmlLine(0), "<p align='left'><nobr>z</nobr></p>");
assert.equal(cachedHtml.htmlLine(1), "<p align='left'><nobr>xy</nobr></p>");
assert.equal(cachedHtml.htmlLine(2), "<p align='left'><nobr>abc<br>def</nobr></p>");
const projectedHtmlMeasures = htmlMeasures;
cachedHtml.apply([{ op: "text", text: "open" }, { op: "color", rgb: 0x123456 }]);
assert.equal(cachedHtml.htmlLine(2), "<p align='left'><nobr>abc<br>def</nobr></p>");
assert.equal(htmlMeasures, projectedHtmlMeasures, "HTML history projection survives open-buffer updates");
cachedHtml.setColumns(2);
assert.equal(cachedHtml.htmlLine(2), "<p align='left'><nobr>cd<br>ef</nobr></p>");
cachedHtml.apply([{ op: "newline" }]);
assert.equal(cachedHtml.htmlLine(0), "<p align='left'><nobr>op<br>en</nobr></p>");
cachedHtml.apply([{ op: "clear", lines: 1 }]);
assert.equal(cachedHtml.htmlLine(0), "<p align='left'><nobr>z</nobr></p>");
htmlMeasure.columnWidth = 2;
htmlMeasure.version += 1;
assert.equal(cachedHtml.htmlLine(2), "<p align='left'><nobr>abcd<br>ef</nobr></p>");
const stableHtmlMeasures = htmlMeasures;
cachedHtml.setColumns(2);
cachedHtml.setWrapOptions(false, false, 4);
assert.equal(cachedHtml.htmlLine(2), "<p align='left'><nobr>abcd<br>ef</nobr></p>");
assert.equal(htmlMeasures, stableHtmlMeasures, "unchanged wrap settings retain the HTML projection");
const wrappedRestored = new ConsoleModel();
wrappedRestored.restore(wrappedMaxLogModel.snapshot());
assert.deepEqual(wrappedRestored.physicalLines.map((line) => line.text), ["def", "x"]);

const wrappedPopModel = new ConsoleModel();
wrappedPopModel.setColumns(3);
wrappedPopModel.apply([{ op: "text", text: "abcdef" }]);
assert.equal(wrappedPopModel.popPrintingHtml(), "abc<br>def");
assert.equal(wrappedPopModel.lines.length, 0);

const longPopModel = new ConsoleModel();
longPopModel.setColumns(1);
longPopModel.apply([{ op: "text", text: `A${"x".repeat(20_000)}` }]);
const longPop = longPopModel.popPrintingHtml();
assert.ok(longPop.startsWith("A<br>x"));
assert.equal(longPop.split("<br>").length, 20_001);
assert.equal(longPopModel.lines.length, 0);

const manyRowsModel = new ConsoleModel();
manyRowsModel.setColumns(1);
manyRowsModel.apply([{ op: "text", text: `A${"x".repeat(100_000)}` }]);
const manyRows = manyRowsModel.popPrintingHtml();
assert.ok(manyRows.startsWith("A<br>x"));
assert.equal(manyRows.split("<br>").length, 100_001);

const unmeasuredPopModel = new ConsoleModel();
unmeasuredPopModel.setColumns(1);
unmeasuredPopModel.setLayoutMeasure({
  columnWidth: 1,
  version: 0,
  measureSegment: (segment) => segment.image ? null : segment.text.length,
  refresh() {},
});
unmeasuredPopModel.apply([
  { op: "text", text: "ab" },
  { op: "image", source: "x", buttonSource: null, mappingSource: null, width: 1, widthPx: true, height: 1, heightPx: true, y: 0, yPx: true, alt: "<img src='x'>", value: null },
]);
assert.equal(unmeasuredPopModel.popPrintingHtml(), "ab<img src='x'>");

const longUnmeasuredPopModel = new ConsoleModel();
longUnmeasuredPopModel.setColumns(1);
longUnmeasuredPopModel.setLayoutMeasure({
  columnWidth: 1,
  version: 0,
  measureSegment: (segment) => segment.image ? null : segment.text.length,
  refresh() {},
});
const longUnmeasuredText = "x".repeat(650_000);
longUnmeasuredPopModel.apply([
  { op: "color", rgb: 0xaabbcc },
  { op: "text", text: longUnmeasuredText },
  { op: "image", source: "x", buttonSource: null, mappingSource: null, width: 0, widthPx: false, height: 1, heightPx: true, y: 0, yPx: true, alt: "<img src='x'>", value: null },
]);
assert.equal(longUnmeasuredPopModel.popPrintingHtml(), `<font color='#AABBCC'>${longUnmeasuredText}</font><img src='x'>`);
assert.equal(longUnmeasuredPopModel.snapshot().open.length, 0);

const lateUnmeasuredPopModel = new ConsoleModel();
lateUnmeasuredPopModel.setColumns(1);
lateUnmeasuredPopModel.setLayoutMeasure({
  columnWidth: 1,
  version: 0,
  measureSegment: (segment) => segment.text === "!" ? null : segment.text.length,
  refresh() {},
});
lateUnmeasuredPopModel.apply([
  { op: "color", rgb: 0xaabbcc },
  { op: "text", text: `${longUnmeasuredText}!` },
]);
assert.equal(lateUnmeasuredPopModel.popPrintingHtml(), `<font color='#AABBCC'>${longUnmeasuredText}!</font>`);
assert.equal(lateUnmeasuredPopModel.snapshot().open.length, 0);

const oversizedPopModel = new ConsoleModel();
oversizedPopModel.setColumns(4_000_000);
oversizedPopModel.apply([{ op: "text", text: `[1] [2]${"&".repeat(3_400_000)}` }]);
const oversizedPopSnapshot = oversizedPopModel.snapshot();
assert.throws(() => oversizedPopModel.popPrintingHtml(), /HTML size limit/);
assert.deepEqual(oversizedPopModel.snapshot(), oversizedPopSnapshot);

const emptyReuseModel = new ConsoleModel();
emptyReuseModel.apply([{ op: "text", text: "open" }, { op: "reuse", text: "" }]);
assert.equal(emptyReuseModel.lines.at(-1)?.text, "open");
emptyReuseModel.apply([{ op: "newline" }]);
assert.equal(emptyReuseModel.lines.at(-1)?.text, "open");

const emptyGroupedModel = new ConsoleModel();
emptyGroupedModel.apply([
  { op: "buttonGroup", value: { type: "int", value: 1 } },
  { op: "newline" },
]);
assert.equal(emptyGroupedModel.lines[0].text, " ");
assert.equal(emptyGroupedModel.lines[0].segments[0].input, undefined);

const unlimitedMaxLogModel = new ConsoleModel();
unlimitedMaxLogModel.setWrapOptions(false, false, 0);
unlimitedMaxLogModel.apply([{ op: "text", text: "x".repeat(8 * 1024 * 1024) }]);
assert.ok(unlimitedMaxLogModel.lines[0]?.text.length <= 8 * 1024 * 1024);

const boundedDivisionModel = new ConsoleModel();
boundedDivisionModel.setWrapOptions(false, false, 2);
boundedDivisionModel.apply([{
  op: "division",
  x: 0,
  xPx: false,
  y: 0,
  yPx: false,
  width: 100,
  widthPx: false,
  height: 100,
  heightPx: false,
  depth: 0,
  color: null,
  relative: true,
  margin: [],
  marginPx: [],
  padding: [],
  paddingPx: [],
  border: [],
  borderPx: [],
  radius: [],
  radiusPx: [],
  borderColors: [],
  head: "<div>",
  ops: [{ op: "text", text: "a\nb\nc" }, { op: "newline" }],
}]);
assert.deepEqual(boundedDivisionModel.lines[0]?.segments[0]?.division?.lines.map((line) => line.text), ["b", "c"]);

const boundedTextModel = new ConsoleModel();
const megabyte = "x".repeat(1024 * 1024);
for (let index = 0; index < 9; index += 1) {
  boundedTextModel.apply([
    { op: "text", text: `${index}${megabyte}` },
    { op: "newline" },
  ]);
}
assert.ok(boundedTextModel.lines.length < 9);
assert.equal(boundedTextModel.lines.at(-1)?.text.startsWith("8"), true);
const oversizedHistoryModel = new ConsoleModel();
oversizedHistoryModel.apply([
  { op: "text", text: "x".repeat(5 * 1024 * 1024) },
  { op: "newline" },
]);
assert.equal(oversizedHistoryModel.lines.length, 0);
assert.equal(oversizedHistoryModel.snapshot().history.length, 0);

const fontFocusModel = new ConsoleModel();
fontFocusModel.apply([
  { op: "buttonColor", rgb: 0x123456 },
  { op: "text", text: "plain" },
  { op: "buttonColor", rgb: null },
  { op: "text", text: "after" },
]);
const restoredFontFocus = new ConsoleModel();
restoredFontFocus.restore(fontFocusModel.snapshot());
assert.equal(restoredFontFocus.popPrintingHtml(), "<font bcolor='#123456'>plain</font>after");
assert.equal(fontFocusModel.lines.at(-1).segments[0].background, undefined);
fontFocusModel.reset();
fontFocusModel.apply([{ op: "text", text: "reset" }]);
assert.equal(fontFocusModel.popPrintingHtml(), "reset");

console.log("console model ok");
