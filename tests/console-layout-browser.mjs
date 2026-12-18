import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-layout-browser.js";
await build({
  stdin: {
    contents: 'export * from "./web/runtime/console-layout.ts"; export { ConsoleModel } from "./web/runtime/console-model.ts";',
    resolveDir: process.cwd(),
    sourcefile: "console-layout-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraConsoleLayoutTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium({ args: ["--font-render-hinting=none"] });
try {
  const page = await browser.newPage();
  await page.setContent(
    "<!doctype html><div id='font-scope' style='--brera-font-force:serif'><div id='console' style='font:16px monospace;width:160px'></div></div>",
  );
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(() => {
    const element = document.querySelector("#console");
    const measure = BreraConsoleLayoutTest.createConsoleLayoutMeasure(element);
    const line = (id, segments) => ({
      id,
      text: segments.map((segment) => segment.text).join(""),
      segments,
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
    });
    const options = {
      columns: 2,
      columnWidth: measure.columnWidth,
      buttonWrap: false,
      compatiLinefeedAs1739: false,
      measure,
      measureSegment: measure.measureSegment,
    };
    const textRows = BreraConsoleLayoutTest.projectConsoleLines(
      [line(1, [{ text: "ABC" }])], options,
    ).map((row) => row.text);
    const image = {
      source: "pixel",
      height: 0,
      heightPx: false,
      width: 0,
      widthPx: false,
      y: 0,
      yPx: false,
    };
    const negativeImage = {
      source: "negative",
      height: 20,
      heightPx: true,
      width: -80,
      widthPx: true,
      y: 0,
      yPx: true,
    };
    const negativeWidth = measure.measureSegment({ text: "", image: negativeImage });
    measure.setImageSize("negative-intrinsic", 40, 20);
    const intrinsicNegativeHeight = measure.measureSegment({
      text: "",
      image: {
        source: "negative-intrinsic",
        height: -20,
        heightPx: true,
        width: 0,
        widthPx: true,
        y: 0,
        yPx: true,
      },
    });
    const negativeRows = BreraConsoleLayoutTest.projectConsoleLines(
      [line(7, [{ text: "A" }, { text: "flip", image: negativeImage }, { text: "B" }])],
      { ...options, columns: 5 },
    ).map((row) => row.text);
    const beforeImage = BreraConsoleLayoutTest.projectConsoleLines(
      [line(2, [{ text: "A" }, { text: "", image }])], options,
    ).length;
    measure.setImageSize("pixel", 40, 20);
    const afterImage = BreraConsoleLayoutTest.projectConsoleLines(
      [line(2, [{ text: "A" }, { text: "", image }])], options,
    ).length;
    element.style.fontSize = "32px";
    measure.refresh();
    const largeFontRows = BreraConsoleLayoutTest.projectConsoleLines(
      [line(3, [{ text: "ABC" }])], {
        ...options,
        columnWidth: measure.columnWidth,
      },
    ).length;
    const fontSegment = { text: "iiii", font: "monospace" };
    const renderedFont = document.createElement("span");
    renderedFont.style.fontFamily = 'var(--brera-font-force, "monospace", "Brera Era Mono", ui-monospace, monospace)';
    renderedFont.textContent = fontSegment.text;
    element.append(renderedFont);
    const inheritedFont = {
      expected: renderedFont.getBoundingClientRect().width,
      measured: measure.measureSegment(fontSegment),
    };
    renderedFont.remove();
    element.parentElement.style.setProperty("--brera-font-force", "monospace");
    measure.refresh();
    const updatedSpan = document.createElement("span");
    updatedSpan.style.fontFamily = 'var(--brera-font-force, "monospace", "Brera Era Mono", ui-monospace, monospace)';
    updatedSpan.textContent = fontSegment.text;
    element.append(updatedSpan);
    const updatedFont = {
      expected: updatedSpan.getBoundingClientRect().width,
      measured: measure.measureSegment(fontSegment),
    };
    updatedSpan.remove();
    const unavailableImage = {
      source: "missing",
      height: 0,
      heightPx: false,
      width: 10,
      widthPx: true,
      y: 0,
      yPx: false,
    };
    const unavailableSegment = { text: "fallback", image: unavailableImage };
    const unavailableDeclared = measure.measureSegment(unavailableSegment);
    const unavailableText = measure.measureSegment({ text: "fallback" });
    const unavailableMarked = measure.markImageUnavailable("missing");
    const unavailableMeasured = measure.measureSegment(unavailableSegment);
    const unavailableVersion = measure.version;
    const unavailableSpec = { ...unavailableImage, source: "shared-spec" };
    const availableSpec = { ...unavailableSpec };
    measure.markImageUnavailable(unavailableSpec.source, unavailableSpec);
    measure.setImageSize(availableSpec.source, 40, 20, availableSpec);
    const specFallback = measure.measureSegment({ text: "fallback", image: unavailableSpec });
    const specAvailable = measure.measureSegment({ text: "fallback", image: availableSpec });
    const specVersion = measure.version;
    const specRestored = measure.setImageSize(unavailableSpec.source, 40, 20, unavailableSpec);
    const specVersionChanged = measure.version > specVersion;
    const specRestoredWidth = measure.measureSegment({ text: "fallback", image: unavailableSpec });
    const weakUnavailableImage = {
      source: "weak-missing",
      height: 0,
      heightPx: false,
      width: 10,
      widthPx: true,
      y: 0,
      yPx: false,
    };
    const weakUnavailableSegment = { text: "fallback", image: weakUnavailableImage };
    measure.markImageUnavailable(weakUnavailableImage.source, weakUnavailableImage);
    for (let index = 0; index < 65_536; index += 1) {
      measure.markImageUnavailable(`weak-cache-${index}`);
    }
    const weakUnavailableRepeat = measure.markImageUnavailable(
      weakUnavailableImage.source,
      weakUnavailableImage,
    );
    const weakUnavailableMeasured = measure.measureSegment(weakUnavailableSegment);
    measure.clearImageSizes();
    const unavailableCleared = measure.measureSegment(unavailableSegment);
    const positionedImage = {
      source: "positioned",
      height: 0,
      heightPx: false,
      width: 2,
      widthPx: true,
      y: 0,
      yPx: false,
    };
    const positionedRows = BreraConsoleLayoutTest.projectConsoleLines(
      [line(4, [{ text: "A" }, { text: "", image: positionedImage, position: 250 }])],
      { ...options, maxRows: 5 },
    ).map((row) => row.text);
    const scaledPositionRows = BreraConsoleLayoutTest.projectConsoleLines(
      [line(8, [{ text: "A" }, { text: "B", position: 100 }])],
      { ...options, columns: 4 },
    ).map((row) => row.text);
    const rectangleWidth = measure.measureSegment({
      text: "",
      rectangle: {
        x: { value: -10, pixels: true },
        y: { value: 0, pixels: true },
        width: { value: 15, pixels: true },
        height: { value: 10, pixels: true },
        color: 0,
        buttonColor: 0,
      },
    });
    const grapheme = "Ae\u0301B👨‍👩‍👧‍👦C";
    const graphemeRows = BreraConsoleLayoutTest.projectConsoleLines(
      [line(5, [{ text: grapheme }])],
      { ...options, columns: 1, maxRows: 20 },
    ).map((row) => row.text);
    const longTail = BreraConsoleLayoutTest.projectConsoleLines(
      [line(6, [{ text: "x".repeat(12_000) }])],
      { ...options, columns: 1, maxRows: 2 },
    );
    const history = Array.from({ length: 20_000 }, (_, index) => line(index + 10, [{ text: "x" }]));
    const tail = BreraConsoleLayoutTest.projectConsoleLines(history, { ...options, maxRows: 2 });
    for (let index = 0; index < 65_536; index += 1) {
      measure.setImageSize("k" + String(index).padStart(5, "0"), 1, 1);
    }
    for (let index = 0; index < 65_536; index += 1) {
      measure.setImageSize("k" + String(index).padStart(5, "0"), 2, 2);
    }
    const hugeImageName = "h".repeat(1_750_000);
    measure.setImageSize(hugeImageName, 1, 1);
    const imageCache = {
      oldEntry: measure.hasImageSize("k01000"),
      newestEntry: measure.hasImageSize("k65535"),
      hugeEntry: measure.hasImageSize(hugeImageName),
    };
    measure.dispose();
    return {
      textRows,
      beforeImage,
      afterImage,
      negativeWidth,
      intrinsicNegativeHeight,
      negativeRows,
      largeFontRows,
      inheritedFont,
      updatedFont,
      unavailableDeclared,
      unavailableText,
      unavailableMarked,
      unavailableMeasured,
      unavailableVersion,
      specFallback,
      specAvailable,
      specRestored,
      specVersionChanged,
      specRestoredWidth,
      weakUnavailableRepeat,
      weakUnavailableMeasured,
      weakUnavailableText: unavailableText,
      unavailableCleared,
      positionedRows,
      scaledPositionRows,
      rectangleWidth,
      graphemeRows,
      grapheme,
      longTail: longTail.map((row) => row.id),
      tail: tail.map((row) => row.id),
      imageCache,
    };
  });
  assert.deepEqual(result.textRows, ["AB", "C"]);
  assert.equal(result.beforeImage, 1);
  assert.equal(result.afterImage, 2);
  assert.equal(result.negativeWidth, 80);
  assert.equal(result.intrinsicNegativeHeight, 40);
  assert.deepEqual(result.negativeRows, ["A", "flip", "B"]);
  assert.equal(result.largeFontRows, 2);
  assert.equal(result.inheritedFont.measured, result.inheritedFont.expected);
  assert.equal(result.updatedFont.measured, result.updatedFont.expected);
  assert.equal(result.unavailableDeclared, 10);
  assert.equal(result.unavailableMarked, true);
  assert.equal(result.unavailableMeasured, result.unavailableText);
  assert.equal(result.weakUnavailableRepeat, false);
  assert.equal(result.weakUnavailableMeasured, result.weakUnavailableText);
  assert.ok(result.unavailableVersion > 0);
  assert.equal(result.specFallback, result.unavailableText);
  assert.equal(result.specAvailable, 10);
  assert.equal(result.specRestored, true);
  assert.equal(result.specVersionChanged, true);
  assert.equal(result.specRestoredWidth, 10);
  assert.equal(result.unavailableCleared, 10);
  assert.deepEqual(result.positionedRows, ["A", ""]);
  assert.deepEqual(result.scaledPositionRows, ["AB"]);
  assert.equal(result.rectangleWidth, 5);
  assert.equal(result.graphemeRows.join(""), result.grapheme);
  assert.ok(result.graphemeRows.includes("e\u0301"));
  assert.ok(result.graphemeRows.includes("👨‍👩‍👧‍👦"));
  assert.deepEqual(result.longTail, [-7_011_998, -7_011_999]);
  assert.deepEqual(result.tail, [20_008, 20_009]);
  assert.deepEqual(result.imageCache, {
    oldEntry: false,
    newestEntry: true,
    hugeEntry: true,
  });
  const columns = await page.evaluate(() => {
    const element = document.querySelector("#console");
    element.parentElement.style.removeProperty("--brera-font-force");
    element.style.font = "18px monospace";
    const measure = BreraConsoleLayoutTest.createConsoleLayoutMeasure(element);
    const model = new BreraConsoleLayoutTest.ConsoleModel();
    model.apply([
      { op: "font", name: "serif" },
      { op: "column", cells: 12, length: 12, padding: 8, right: false },
      { op: "button", label: "ii", value: { type: "int", value: 1 } },
      { op: "button", label: "ii        ", value: { type: "int", value: 2 } },
      { op: "text", text: "  tail" },
      { op: "newline" },
    ]);
    const restored = new BreraConsoleLayoutTest.ConsoleModel();
    restored.restore(model.snapshot());
    restored.setLayoutMeasure(measure);
    const row = restored.displayLines[0];
    const widths = row.segments.slice(0, 2).map(s => measure.measureSegment(s) + (s.columnInset ?? 0));
    const target = measure.measureSegment({ text: " ".repeat(12) });
    element.style.setProperty("--brera-font-force", "monospace");
    measure.refresh();
    const reset = restored.displayLine(0);
    measure.dispose();
    return { widths, target, reset, tail: row.segments.at(-1).text, choices: row.segments.slice(0, 2).map(s => s.input.value) };
  });
  assert.ok(Math.abs(columns.widths[0] + columns.widths[1] - columns.target) < 0.1);
  assert.equal(columns.reset, "iiii          tail");
  assert.equal(columns.tail, "  tail");
  assert.deepEqual(columns.choices, [1, 2]);
  console.log("console layout browser ok");
} finally {
  await browser.close();
}
