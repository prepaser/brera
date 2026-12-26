import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-renderer-browser.js";
await build({
  stdin: {
    contents: [
      'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts";',
      'export { createConsoleLayoutMeasure } from "./web/runtime/console-layout.ts";',
      'export { updateConsoleSelection } from "./web/runtime/console-selection.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "console-renderer-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraConsoleRendererTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium({ args: ["--font-render-hinting=none"] });
try {
  const page = await browser.newPage();
  await page.setContent(
    "<!doctype html><div id='console' class='console' style='font:16px monospace;width:160px'></div><div id='choices' class='console' style='font:16px monospace;width:20px'></div>",
  );
  await page.addScriptTag({ path: bundle });
  const rows = await page.evaluate(async () => {
    const element = document.querySelector("#console");
    const probe = document.createElement("span");
    probe.style.cssText = "position:fixed;left:-10000px;visibility:hidden;white-space:pre";
    document.body.append(probe);
    let imageSeen = false;
    const measure = {
      columnWidth: 1,
      version: 0,
      measureSegment(segment) {
        probe.style.font = getComputedStyle(element).font;
        probe.textContent = segment.text;
        return segment.image ? 40 : probe.getBoundingClientRect().width;
      },
      setImageSize() {
        if (imageSeen) return false;
        imageSeen = true;
        measure.version += 1;
        return true;
      },
      refresh() {},
      dispose() { probe.remove(); },
    };
    probe.textContent = "-";
    measure.columnWidth = probe.getBoundingClientRect().width;
    const image = {
      source: "pixel",
      height: 0,
      heightPx: false,
      width: 0,
      widthPx: false,
      y: 0,
      yPx: false,
    };
    const line = {
      id: 1,
      text: "Ax",
      segments: [{ text: "A" }, { text: "x", image }],
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
    };
    const renderer = new BreraConsoleRendererTest.ConsoleRenderer(element, {
      limit: 20,
      onInput: () => false,
    });
    renderer.setWrapOptions({
      columns: 2,
      columnWidth: measure.columnWidth,
      buttonWrap: false,
      compatiLinefeedAs1739: false,
      measure,
      measureSegment: measure.measureSegment,
    });
    renderer.setImageResolver(async () => ({ width: 40, height: 20 }));
    renderer.render([line]);
    await new Promise((resolve) => setTimeout(resolve, 100));
    const rows = [...element.querySelectorAll(".console-line")].map((row) => row.textContent);
    const positionRoot = document.createElement("div");
    positionRoot.className = "console";
    positionRoot.style.cssText = "width:240px;font:16px monospace";
    document.body.append(positionRoot);
    const positionRenderer = new BreraConsoleRendererTest.ConsoleRenderer(positionRoot);
    positionRenderer.render([{
      id: 2,
      text: "x",
      segments: [{ text: "x", position: 100 }],
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
    }]);
    const positionLeft = positionRoot.querySelector(".console-line > span")?.style.left;
    positionRoot.remove();
    const choicesElement = document.querySelector("#choices");
    const choiceMeasure = BreraConsoleRendererTest.createConsoleLayoutMeasure(choicesElement);
    const model = new BreraConsoleRendererTest.ConsoleModel();
    model.setColumns(2);
    model.setLayoutMeasure(choiceMeasure);
    model.apply([
      { op: "buttonGroup", value: { type: "int", value: 7n } },
      { op: "text", text: "wrapped-choice" },
      { op: "buttonGroup", value: null },
      { op: "newline" },
    ]);
    const choiceRenderer = new BreraConsoleRendererTest.ConsoleRenderer(choicesElement);
    choiceRenderer.setWrapOptions(model.physicalWrapOptions);
    choiceRenderer.render(model.physicalLines, model.activeChoiceGeneration, model.choicesClickable);
    model.activateChoices(41n, true);
    choiceRenderer.render(model.physicalLines, model.activeChoiceGeneration, model.choicesClickable);
    const activated = [...choicesElement.querySelectorAll("button.console-choice")]
      .map(button => ({ generation: button.dataset.inputGeneration, disabled: button.disabled }));
    model.rebindActiveChoices(42n, true);
    choiceRenderer.render(model.physicalLines, model.activeChoiceGeneration, model.choicesClickable);
    const rebound = [...choicesElement.querySelectorAll("button.console-choice")]
      .map(button => ({ generation: button.dataset.inputGeneration, disabled: button.disabled }));
    model.deactivateChoices();
    choiceRenderer.render(model.physicalLines, model.activeChoiceGeneration, model.choicesClickable);
    const deactivated = [...choicesElement.querySelectorAll("button.console-choice")]
      .map(button => button.disabled);
    model.setLayoutMeasure(null);
    const measureDetached = model.physicalWrapOptions.measure === undefined;
    const negativeRoot = document.createElement("div");
    negativeRoot.className = "console";
    negativeRoot.style.cssText = "width:240px;font:16px monospace";
    document.body.append(negativeRoot);
    const negativeRenderer = new BreraConsoleRendererTest.ConsoleRenderer(negativeRoot);
    negativeRenderer.render([{
      id: 99,
      text: "AB",
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [
        { text: "A" },
        { text: "", space: { value: -8, pixels: true } },
        { text: "B" },
      ],
    }]);
    const negativeLine = negativeRoot.querySelector(".console-line");
    const negativeText = [...negativeLine.querySelectorAll(":scope > span")];
    const negativeGeometry = {
      aRight: negativeText[0]?.getBoundingClientRect().right ?? 0,
      bLeft: negativeText.at(-1)?.getBoundingClientRect().left ?? 0,
      margin: negativeLine.querySelector(".console-space")?.style.marginInlineEnd ?? "",
    };
    negativeRoot.remove();
    const kindRoot = document.createElement("section");
    kindRoot.className = "console";
    kindRoot.style.cssText = "width:240px;font:16px monospace";
    document.body.append(kindRoot);
    const kindRenderer = new BreraConsoleRendererTest.ConsoleRenderer(kindRoot);
    const kindLine = {
      id: 100,
      text: "[1][tag]",
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [
        { text: "[1]", input: { type: "int", value: 1n }, inputGeneration: "kind" },
        { text: "[tag]", input: { type: "string", value: "tag" }, inputGeneration: "kind" },
      ],
    };
    const choiceStates = (inputKind) => {
      kindRenderer.render([kindLine], "kind", true, inputKind);
      return [...kindRoot.querySelectorAll("button.console-choice")]
        .map((button) => ({ type: button.dataset.inputType, disabled: button.disabled }));
    };
    const integerChoices = choiceStates("integer");
    const stringChoices = choiceStates("string");
    kindRoot.remove();
    const rectangleStyle = document.createElement("style");
    rectangleStyle.textContent = `
      .rectangle-root .console-line { line-height: 20px; white-space: pre; }
      .rectangle-root .console-rectangle {
        display: inline-block;
        vertical-align: top;
        position: relative;
        overflow: visible;
        line-height: 0;
      }
      .rectangle-root .console-rectangle-fill {
        position: absolute;
        display: block;
        pointer-events: none;
      }
    `;
    document.head.append(rectangleStyle);
    const rectangleRoot = document.createElement("div");
    rectangleRoot.className = "console rectangle-root";
    rectangleRoot.style.cssText =
      "display:block;width:400px;height:120px;padding:0;border:0;font:16px/20px monospace";
    document.body.append(rectangleRoot);
    const rectangleRenderer = new BreraConsoleRendererTest.ConsoleRenderer(rectangleRoot);
    const rectangleLine = (id, label, y, height) => ({
      id,
      text: `${label}T`,
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [
        { text: label },
        {
          text: "",
          rectangle: {
            x: { value: 10, pixels: true },
            y: { value: y, pixels: true },
            width: { value: 30, pixels: true },
            height: { value: height, pixels: true },
            color: 0x123456,
            buttonColor: 0x654321,
          },
        },
        { text: "T" },
      ],
    });
    rectangleRenderer.render([
      rectangleLine(201, "N", -12, 50),
      rectangleLine(202, "Z", 0, 20),
      rectangleLine(203, "P", 15, 80),
    ]);
    const rectangleGeometry = [...rectangleRoot.querySelectorAll(".console-line")].map((row) => {
      const spans = [...row.querySelectorAll(":scope > span")];
      const shape = row.querySelector(".console-rectangle-fill");
      const rowRect = row.getBoundingClientRect();
      const shapeRect = shape.getBoundingClientRect();
      return {
        row: rowRect.toJSON(),
        text: spans[0].getBoundingClientRect().toJSON(),
        trailing: spans.at(-1).getBoundingClientRect().toJSON(),
        shape: shapeRect.toJSON(),
      };
    });
    rectangleStyle.remove();
    rectangleRoot.remove();
    const mapCanvas = document.createElement("canvas");
    mapCanvas.width = mapCanvas.height = 2;
    const mapContext = mapCanvas.getContext("2d");
    if (!mapContext) throw new Error("map canvas unavailable");
    mapContext.fillStyle = "#123456";
    mapContext.fillRect(0, 0, 2, 2);
    const map = { url: mapCanvas.toDataURL(), width: 2, height: 2, x: 0, y: 0 };
    const mappedColors = {};
    for (const [id, width, height] of [
      ["positive", 20, 20],
      ["negative-width", -20, 20],
      ["negative-height", 20, -20],
      ["negative-both", -20, -20],
    ]) {
      const root = document.createElement("div");
      root.className = "console";
      root.style.cssText = "width:240px;font:16px/20px monospace";
      document.body.append(root);
      const selected = [];
      const mappedRenderer = new BreraConsoleRendererTest.ConsoleRenderer(root, {
        onInput: (_value, _event, mapColor) => {
          selected.push(mapColor);
          return true;
        },
      });
      mappedRenderer.setImageResolver(async () => map);
      mappedRenderer.render([{
        id: 101,
        text: "",
        alignment: "LEFT",
        noBreak: false,
        single: false,
        transient: false,
        segments: [{
          text: "",
          input: { type: "int", value: 1n },
          inputGeneration: "map",
          image: {
            source: "image",
            buttonSource: null,
            mappingSource: "map",
            height,
            heightPx: true,
            width,
            widthPx: true,
            y: 0,
            yPx: true,
          },
        }],
      }], "map", true, "integer");
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
      const imageElement = root.querySelector("img");
      if (!imageElement) throw new Error("mapped image missing");
      const rect = imageElement.getBoundingClientRect();
      const click = async (x, y) => {
        imageElement.dispatchEvent(new MouseEvent("click", {
          bubbles: true,
          clientX: x,
          clientY: y,
        }));
        return await selected.at(-1);
      };
      mappedColors[id] = {
        center: await click(rect.left + rect.width / 2, rect.top + rect.height / 2),
        edge: await click(rect.left + 1, rect.top + 1),
      };
      root.remove();
    }
    const fallbackRoot = document.createElement("div");
    fallbackRoot.className = "console";
    fallbackRoot.style.cssText = "width:240px;font:16px/20px monospace";
    document.body.append(fallbackRoot);
    const fallbackColors = [];
    const fallbackRenderer = new BreraConsoleRendererTest.ConsoleRenderer(fallbackRoot, {
      onInput: (_value, _event, mapColor) => {
        fallbackColors.push(mapColor);
        return true;
      },
    });
    fallbackRenderer.setImageResolver(async (name) => name === "fallback-map" ? map : null);
    fallbackRenderer.render([{
      id: 102,
      text: "fallback",
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [{
        text: "fallback",
        input: { type: "int", value: 1n },
        inputGeneration: "fallback",
        image: {
          source: "fallback-main",
          buttonSource: null,
          mappingSource: "fallback-map",
          height: 20,
          heightPx: true,
          width: 20,
          widthPx: true,
          y: 0,
          yPx: true,
        },
      }],
    }], "fallback", true, "integer");
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    fallbackRoot.querySelector("button")?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
    const fallbackMapColor = await fallbackColors.at(-1);
    fallbackRoot.remove();
    choiceMeasure.dispose();
    return {
      rows,
      positionLeft,
      activated,
      rebound,
      deactivated,
      measureDetached,
      integerChoices,
      stringChoices,
      negativeGeometry,
      rectangleGeometry,
      mappedColors,
      fallbackMapColor,
    };
  });
  assert.deepEqual(rows.rows, ["A", ""]);
  assert.equal(rows.positionLeft, "16px");
  assert.ok(rows.activated.length > 1, "the choice should span multiple physical rows");
  assert.ok(rows.activated.every(({ generation, disabled }) => generation === "41" && !disabled));
  assert.ok(rows.rebound.every(({ generation, disabled }) => generation === "42" && !disabled));
  assert.ok(rows.deactivated.every(Boolean));
  assert.equal(rows.measureDetached, true);
  assert.ok(rows.negativeGeometry.bLeft < rows.negativeGeometry.aRight);
  assert.equal(rows.negativeGeometry.margin, "-8px");
  assert.deepEqual(rows.integerChoices, [
    { type: "int", disabled: false },
    { type: "string", disabled: true },
  ]);
  assert.deepEqual(rows.stringChoices, [
    { type: "int", disabled: false },
    { type: "string", disabled: false },
  ]);
  assert.deepEqual(rows.rectangleGeometry.map(({ row }) => Math.round(row.height)), [20, 20, 20]);
  assert.deepEqual(rows.rectangleGeometry.map(({ shape }) => Math.round(shape.height)), [50, 20, 80]);
  const rectangleTextOffset =
    rows.rectangleGeometry[1].text.top - rows.rectangleGeometry[1].row.top;
  for (const geometry of rows.rectangleGeometry) {
    assert.ok(Math.abs(geometry.text.top - geometry.row.top - rectangleTextOffset) < 1);
    assert.ok(Math.abs(geometry.trailing.left - rows.rectangleGeometry[0].trailing.left) < 1);
  }
  assert.ok(Math.abs(rows.rectangleGeometry[0].shape.top - rows.rectangleGeometry[0].row.top + 12) < 1);
  assert.ok(Math.abs(rows.rectangleGeometry[1].shape.top - rows.rectangleGeometry[1].row.top) < 1);
  assert.ok(Math.abs(rows.rectangleGeometry[2].shape.top - rows.rectangleGeometry[2].row.top - 15) < 1);
  assert.ok(rows.rectangleGeometry[2].shape.bottom > rows.rectangleGeometry[2].row.bottom);
  assert.deepEqual(rows.mappedColors, {
    positive: { center: 0x123456, edge: 0x123456 },
    "negative-width": { center: 0x123456, edge: 0x123456 },
    "negative-height": { center: 0x123456, edge: 0x123456 },
    "negative-both": { center: 0x123456, edge: 0x123456 },
  });
  assert.equal(rows.fallbackMapColor, 0, "failed main images must not retain source maps");
  const selection = await page.evaluate(async () => {
    const root = document.createElement("div");
    root.className = "console";
    root.style.cssText = "position:fixed;left:0;top:0;width:200px;height:160px;overflow:auto;display:flex;flex-direction:column;font:16px/20px monospace";
    const fragment = document.createDocumentFragment();
    const rows = Array.from({ length: 5_000 }, (_, index) => {
      const row = document.createElement("div");
      row.className = "console-line";
      row.style.cssText = "position:relative;flex:0 0 20px;height:20px";
      row.textContent = `line ${index}`;
      fragment.append(row);
      return row;
    });
    const nestedRows = [];
    for (const fixed of [true, false]) {
      const segment = document.createElement("span");
      segment.className = "console-division-segment";
      segment.style.cssText = "position:relative;display:inline-block;width:0;height:0";
      const division = document.createElement("span");
      division.className = fixed ? "console-division console-division--absolute" : "console-division";
      division.style.cssText = fixed
        ? "position:fixed;left:10px;top:20px;width:120px;height:20px"
        : "position:absolute;left:0;top:50020px;width:120px;height:20px";
      const nested = document.createElement("span");
      nested.className = "console-line";
      nested.style.cssText = "display:block;height:20px";
      nested.textContent = fixed ? "fixed division" : "relative division";
      nestedRows.push(nested);
      division.append(nested);
      segment.append(division);
      rows[0].append(segment);
    }
    root.append(fragment);
    document.body.append(root);
    BreraConsoleRendererTest.updateConsoleSelection(root);
    const range = document.createRange();
    range.setStart(rows[0].firstChild, 0);
    range.setEnd(rows.at(-1).firstChild, rows.at(-1).firstChild.length);
    const selected = document.getSelection();
    selected.removeAllRanges();
    selected.addRange(range);
    const frame = () => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
    await frame();
    root.scrollTop = 50_000;
    await frame();
    const nativeBounds = Element.prototype.getBoundingClientRect;
    let reads = 0;
    Element.prototype.getBoundingClientRect = function () {
      reads += 1;
      return nativeBounds.call(this);
    };
    try {
      root.dispatchEvent(new Event("scroll"));
      await frame();
      const repaintReads = reads;
      const visiblePainted = [...root.querySelectorAll(":scope > .console-selection-row")]
        .map(row => rows.indexOf(row));
      const nestedPainted = nestedRows.map(row => row.classList.contains("console-selection-row"));
      reads = 0;
      root.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
      await frame();
      const pointerReads = reads;
      range.setStart(rows[2_501].firstChild, 0);
      range.setEnd(rows[2_501].firstChild, rows[2_501].firstChild.length);
      root.dispatchEvent(new PointerEvent("pointermove", { bubbles: true }));
      await frame();
      const changedPainted = [...root.querySelectorAll(":scope > .console-selection-row")]
        .map(row => rows.indexOf(row));
      const changedNestedPainted = nestedRows.map(row => row.classList.contains("console-selection-row"));
      selected.removeAllRanges();
      await frame();
      return { repaintReads, pointerReads, visiblePainted, nestedPainted, changedPainted, changedNestedPainted, remaining: root.querySelectorAll(".console-selection-row").length };
    } finally {
      Element.prototype.getBoundingClientRect = nativeBounds;
      root.remove();
    }
  });
  assert.ok(selection.repaintReads < 100, `selection repaint measured too many rows: ${selection.repaintReads}`);
  assert.equal(selection.pointerReads, 0, "unchanged selection should not repaint on pointer movement");
  assert.ok(selection.visiblePainted.includes(2_500), "visible selection was not painted");
  assert.ok(selection.visiblePainted.every(index => index >= 2_499 && index < 2_510));
  assert.deepEqual(selection.nestedPainted, [true, true], "visible nested divisions must paint when their parent is offscreen");
  assert.deepEqual(selection.changedPainted, [2_501], "a changed selection must repaint its current row");
  assert.deepEqual(selection.changedNestedPainted, [false, false]);
  assert.equal(selection.remaining, 0, "cleared selection must remove all paint");
  const layoutCache = await page.evaluate(() => {
    const root = document.createElement("div");
    root.style.cssText = "font:16px monospace;width:800px;height:400px;overflow:auto";
    document.body.append(root);
    const renderer = new BreraConsoleRendererTest.ConsoleRenderer(root, { limit: 2000 });
    const measures = [];
    renderer.setWrapOptions({
      columns: 80, columnWidth: 1, buttonWrap: false, compatiLinefeedAs1739: false,
      measureSegment(segment) { measures.push(segment.text); return segment.text.length; },
    });
    const lines = Array.from({ length: 1000 }, (_, index) => ({
      id: index + 1, text: `history ${index}`, segments: [{ text: `history ${index}` }],
      alignment: "LEFT", noBreak: false, single: false, transient: false,
    }));
    const choice = { text: "[7]", input: { type: "int", value: 7n }, inputGeneration: "1" };
    lines.push({ id: 1001, text: "[7]", segments: [choice], alignment: "LEFT", noBreak: false, single: false, transient: false });
    const steps = [];
    for (const [label, generation, clickable, kind] of [
      ["initial", "1", true, "integer"], ["unchanged", "1", true, "integer"],
      ["busy", "1", false, "integer"], ["released", "1", true, "integer"],
      ["next", "2", true, "integer"], ["string", "2", true, "string"],
    ]) {
      if (label === "next") choice.inputGeneration = "2";
      measures.length = 0;
      const stringify = JSON.stringify;
      let fingerprints = 0;
      JSON.stringify = (...args) => { fingerprints += 1; return stringify(...args); };
      try {
        renderer.render(lines, generation, clickable, kind);
      } finally {
        JSON.stringify = stringify;
      }
      const button = root.querySelector("button.console-choice");
      steps.push({ label, measures: [...measures], fingerprints, generation: button.dataset.inputGeneration, disabled: button.disabled });
    }
    root.remove();
    return steps;
  });
  assert.equal(layoutCache[0].measures.length, 1001);
  assert.deepEqual(layoutCache[1].measures, []);
  for (const step of layoutCache.slice(2)) {
    assert.deepEqual(step.measures, ["[7]"]);
    assert.ok(step.fingerprints < 20, `${step.label} serialized ${step.fingerprints} rows`);
  }
  assert.equal(layoutCache[2].disabled, true);
  assert.equal(layoutCache[3].disabled, false);
  assert.equal(layoutCache[4].generation, "2");
  assert.equal(layoutCache[4].disabled, false);
  const historical = await page.evaluate(() => {
    const root = document.createElement("div");
    root.style.cssText = "font:16px monospace;width:800px;height:400px;overflow:auto";
    document.body.append(root);
    const renderer = new BreraConsoleRendererTest.ConsoleRenderer(root);
    const measured = [];
    renderer.setWrapOptions({
      columns: 80, columnWidth: 1, buttonWrap: false, compatiLinefeedAs1739: false,
      measureSegment(segment) { measured.push(segment.text); return segment.text.length; },
    });
    const lines = [];
    const add = (generation) => {
      const text = `[${generation}]`;
      lines.push({
        id: Number(generation), text, alignment: "LEFT", noBreak: false, single: false, transient: false,
        segments: [{ text, input: { type: "int", value: BigInt(generation) }, inputGeneration: generation }],
      });
    };
    const render = (generation, clickable, kind) => {
      measured.length = 0;
      renderer.render(lines, generation, clickable, kind);
      return {
        measured: [...measured],
        buttons: [...root.querySelectorAll("button.console-choice")].map(button => ({
          generation: button.dataset.inputGeneration, disabled: button.disabled, tabIndex: button.tabIndex,
        })),
      };
    };
    add("1");
    render("1", true, "integer");
    add("2");
    render("2", true, "integer");
    const old = root.querySelector('button[data-input-generation="1"]');
    const busy = render("2", false, "integer");
    const string = render("2", true, "string");
    const retained = old === root.querySelector('button[data-input-generation="1"]');
    add("3");
    const next = render("3", true, "integer");
    const restore = render("1", true, "integer");
    root.remove();
    return { busy, string, retained, next, restore };
  });
  assert.equal(historical.retained, true);
  assert.deepEqual(historical.busy.measured, ["[2]"]);
  assert.deepEqual(historical.string.measured, ["[2]"]);
  assert.deepEqual(historical.next.measured, ["[3]", "[2]"]);
  assert.deepEqual(historical.restore.buttons.map(button => button.disabled), [false, true, true]);
  assert.equal(historical.restore.buttons[0].tabIndex, 0);
  const imageBatch = await page.evaluate(async () => {
    const results = [];
    for (const [width, nested] of [[16, false], [0, false], [0, true]]) {
      const root = document.createElement("div");
      root.style.cssText = "font:16px monospace;width:200px;height:100px;overflow:auto";
      document.body.append(root);
      const model = new BreraConsoleRendererTest.ConsoleModel();
      const renderer = new BreraConsoleRendererTest.ConsoleRenderer(root);
      const measure = BreraConsoleRendererTest.createConsoleLayoutMeasure(root);
      renderer.setWrapOptions({ columns: 4, columnWidth: measure.columnWidth, measure, measureSegment: measure.measureSegment, buttonWrap: false, compatiLinefeedAs1739: false });
      const ops = [];
      for (let index = 0; index < 8; index += 1) {
        ops.push({ op: "image", source: `batch-${index}`, buttonSource: null, mappingSource: null, height: 16, heightPx: true, width, widthPx: true, y: 0, yPx: true, alt: "image", value: null });
        if (width) ops.push({ op: "newline" });
      }
      if (!width) ops.push({ op: "newline" });
      model.apply(nested ? [{ op: "division", x: 0, xPx: true, y: 0, yPx: true, width: 40, widthPx: true, height: 100, heightPx: true, depth: 0, color: null, relative: true, margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>", ops }, { op: "newline" }] : ops);
      let calls = 0;
      renderer.setImageResolver(async () => {
        calls += 1;
        return { url: "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==", width: 8, height: 8, x: 0, y: 0 };
      });
      renderer.render(model.lines);
      for (let frame = 0; frame < 20; frame += 1) {
        await new Promise(requestAnimationFrame);
        if (frame >= 2 && root.querySelectorAll(".console-image img").length === 8) break;
      }
      results.push({ width, nested, calls, images: root.querySelectorAll(".console-image img").length, rows: nested ? root.querySelectorAll(".console-division .console-line").length : root.children.length });
      measure.dispose();
      root.remove();
    }
    return results;
  });
  for (const result of imageBatch) {
    assert.equal(result.images, 8);
    assert.ok(result.calls <= 16, `image resolution was repeated ${result.calls} times`);
  }
  assert.equal(imageBatch[1].rows, 4, "inferred widths must reflow after image resolution");
  assert.equal(imageBatch[2].rows, 4, "nested inferred widths must reflow after image resolution");
  const staggeredImages = await page.evaluate(async () => {
    const root = document.createElement("div");
    root.style.cssText = "font:16px monospace;width:200px;height:100px;overflow:auto";
    document.body.append(root);
    const model = new BreraConsoleRendererTest.ConsoleModel();
    const renderer = new BreraConsoleRendererTest.ConsoleRenderer(root);
    const measure = BreraConsoleRendererTest.createConsoleLayoutMeasure(root);
    renderer.setWrapOptions({ columns: 20, columnWidth: measure.columnWidth, measure, measureSegment: measure.measureSegment, buttonWrap: false, compatiLinefeedAs1739: false });
    const ops = [];
    for (let index = 0; index < 8; index += 1) {
      ops.push({ op: "image", source: `stagger-${index}`, buttonSource: null, mappingSource: null, height: 16, heightPx: true, width: 16, widthPx: true, y: 0, yPx: true, alt: "image", value: null }, { op: "newline" });
    }
    model.apply(ops);
    let calls = 0;
    const pending = new Map();
    renderer.setImageResolver((name) => new Promise((resolve) => { calls += 1; pending.set(name, resolve); }));
    renderer.render(model.lines);
    const image = { url: "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==", width: 8, height: 8, x: 0, y: 0 };
    for (let index = 0; index < 8; index += 1) {
      pending.get(`stagger-${index}`)(image);
      await Promise.resolve();
      renderer.render(model.lines);
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
    }
    const result = { calls, images: root.querySelectorAll(".console-image img").length };
    measure.dispose();
    root.remove();
    return result;
  });
  assert.deepEqual(staggeredImages, { calls: 8, images: 8 });
  const batchedAppend = await page.evaluate(() => {
    const run = (batch) => {
      const root = document.createElement("div");
      root.style.cssText = "font:16px monospace;width:160px;height:120px;overflow:auto";
      document.body.append(root);
      const model = new BreraConsoleRendererTest.ConsoleModel();
      const renderer = new BreraConsoleRendererTest.ConsoleRenderer(root, { limit: 300 });
      const measure = BreraConsoleRendererTest.createConsoleLayoutMeasure(root);
      model.setColumns(10);
      model.setLayoutMeasure(measure);
      renderer.setWrapOptions(model.physicalWrapOptions);
      const render = () => renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable, "integer");
      const initial = Array.from({ length: 65 }, (_, i) => [{ op: "text", text: `Initial ${i}` }, { op: "newline" }]).flat();
      model.apply(initial);
      render();
      root.scrollTop = root.scrollHeight / 2;
      const anchor = root.children[30];
      const before = anchor.getBoundingClientRect().top;
      const additions = Array.from({ length: 70 }, (_, i) => [
        i === 20 ? { op: "button", label: "Choose", value: { type: "int", value: 7n } } : { op: "text", text: `한글 상태 ${i} 긴 문장입니다` },
        { op: "newline" },
      ]);
      if (batch) {
        model.apply(additions.flat());
        render();
      } else {
        for (const ops of additions) {
          model.apply(ops);
          render();
        }
      }
      const result = {
        html: root.innerHTML,
        heights: [...root.children].map((row) => row.getBoundingClientRect().height),
        anchor: anchor.getBoundingClientRect().top - before,
        scrollTop: root.scrollTop,
      };
      measure.dispose();
      root.remove();
      return result;
    };
    return [run(false), run(true)];
  });
  assert.deepEqual(batchedAppend[1], batchedAppend[0], "batching must preserve wrapping, choices and scroll position");
  const reconciliation = await page.evaluate(() => {
    const root = document.createElement("div");
    root.style.cssText = "font:16px monospace;width:400px;height:100px;overflow:auto";
    document.body.append(root);
    const model = new BreraConsoleRendererTest.ConsoleModel();
    const renderer = new BreraConsoleRendererTest.ConsoleRenderer(root, { limit: 3 });
    const render = () => renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable, "integer");
    model.setColumns(10);
    renderer.setWrapOptions(model.physicalWrapOptions);
    model.apply([{ op: "button", label: "First", value: { type: "int", value: 7n } }, { op: "newline" }]);
    model.activateChoices(1, true);
    render();
    root.querySelector("button").focus();
    model.setColumns(8);
    renderer.setWrapOptions(model.physicalWrapOptions);
    render();
    const resizedFocus = document.activeElement?.textContent;
    model.setColumns(2);
    renderer.setWrapOptions(model.physicalWrapOptions);
    render();
    const wrappedFocus = document.activeElement?.textContent;
    model.deactivateChoices();
    render();
    const disabledFocus = document.activeElement?.matches("button.console-choice") ?? false;
    model.reset();
    model.setColumns(80);
    model.setWrapOptions(false, false, 3);
    renderer.setWrapOptions(model.physicalWrapOptions);
    model.apply([{ op: "plainText", text: "a" }, { op: "newline" }, { op: "plainText", text: "b" }, { op: "newline" }]);
    render();
    const first = root.firstElementChild;
    let depthQueries = 0;
    const query = root.querySelectorAll.bind(root);
    root.querySelectorAll = (...args) => { depthQueries += 1; return query(...args); };
    model.apply([{ op: "plainText", text: "c" }, { op: "newline" }]);
    render();
    const retained = root.firstElementChild === first;
    model.apply([{ op: "plainText", text: "d" }, { op: "newline" }]);
    render();
    const rows = [...root.children].map((row) => row.textContent);
    root.remove();
    return { resizedFocus, wrappedFocus, disabledFocus, retained, rows, depthQueries };
  });
  assert.equal(reconciliation.resizedFocus, "First");
  assert.equal(reconciliation.wrappedFocus, "Fi");
  assert.equal(reconciliation.disabledFocus, false);
  assert.equal(reconciliation.retained, true);
  assert.deepEqual(reconciliation.rows, ["b", "c", "d"]);
  assert.equal(reconciliation.depthQueries, 0);
  const changedWindow = await page.evaluate(() => {
    const root = document.createElement("div");
    root.style.cssText = "font:16px monospace;width:400px;height:150px;overflow:auto";
    document.body.append(root);
    const renderer = new BreraConsoleRendererTest.ConsoleRenderer(root, { limit: 2000 });
    const line = (id) => ({
      id,
      text: String(id),
      segments: [{ text: String(id), ...(id === 1000 ? { input: { type: "int", value: 1n }, inputGeneration: "1" } : {}) }],
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
    });
    const first = Array.from({ length: 2000 }, (_, i) => line(i + 1));
    renderer.render(first, "1", true, "integer");
    root.children[999].querySelector("button").focus();
    root.scrollTop = root.children[999].offsetTop - root.offsetTop;
    const anchor = root.children[999];
    const top = anchor.getBoundingClientRect().top;
    const previous = new Set(root.children);
    const next = [...first.slice(25, 1700), line(3001), ...first.slice(1701), ...Array.from({ length: 25 }, (_, i) => line(2001 + i))];
    let retainedMoves = 0;
    const insert = root.insertBefore.bind(root);
    root.insertBefore = (node, reference) => {
      if (previous.has(node)) retainedMoves += 1;
      return insert(node, reference);
    };
    renderer.render(next, "1", true, "integer");
    const window = {
      retainedMoves,
      rows: [...root.children].map((row) => row.textContent),
      anchor: anchor.getBoundingClientRect().top - top,
      focus: document.activeElement === anchor.querySelector("button"),
    };
    const reordered = [...next];
    [reordered[10], reordered[11], reordered[12]] = [reordered[12], reordered[10], reordered[11]];
    renderer.render(reordered, "1", true, "integer");
    const order = [...root.children].map((row) => row.textContent);
    root.remove();
    return { ...window, expected: next.map((row) => row.text), order, reordered: reordered.map((row) => row.text) };
  });
  assert.deepEqual(changedWindow.rows, changedWindow.expected);
  assert.deepEqual(changedWindow.order, changedWindow.reordered);
  assert.ok(changedWindow.retainedMoves < 10, `moved ${changedWindow.retainedMoves} retained rows`);
  assert.equal(changedWindow.anchor, 0);
  assert.equal(changedWindow.focus, true);
  console.log("console renderer browser ok");
} finally {
  await browser.close();
}
