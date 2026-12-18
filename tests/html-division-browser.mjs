import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/html-division-browser.js";
await build({
  stdin: {
    contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts"; export { ProjectHost } from "./web/runtime/project.ts"; export { ClientBackgroundRenderer } from "./web/runtime/client-background.ts"; export { InputState } from "./web/runtime/input-state.ts";',
    resolveDir: process.cwd(),
    sourcefile: "html-division-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraConsoleTest",
  platform: "browser",
  outfile: bundle,
});

const style = await readFile("runtime/style.css", "utf8");
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent(
    `<!doctype html><style>${style}</style><section id="console" class="console" style="position:absolute;left:100px;top:150px;width:400px;height:300px;padding:0;border:0"></section>`,
  );
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    const selected = [];
    const model = new BreraConsoleTest.ConsoleModel();
    const renderer = new BreraConsoleTest.ConsoleRenderer(document.querySelector("#console"), {
      onInput: (value) => {
        selected.push(value);
        return true;
      },
    });
    model.apply([
      {
        op: "division",
        x: 4,
        xPx: true,
        y: 3,
        yPx: true,
        width: 80,
        widthPx: true,
        height: 40,
        heightPx: true,
        depth: -1,
        color: 0x503030,
        relative: true,
        margin: [],
        marginPx: [],
        padding: [1, 2, 1, 2],
        paddingPx: [true, true, true, true],
        border: [1, 1, 1, 1],
        borderPx: [true, true, true, true],
        radius: [2, 2, 2, 2],
        radiusPx: [true, true, true, true],
        borderColors: [0x112233, 0x112233, 0x112233, 0x112233],
        head: "<div xpos='4px' ypos='3px' width='80px' height='40px'>",
        ops: [
          { op: "text", text: "child" },
          { op: "position", x: 12 },
          { op: "button", label: "pick", value: { type: "int", value: 7 } },
        ],
      },
      { op: "newline" },
    ]);
    model.activateChoices(9, true);
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    const division = document.querySelector(".console-division");
    const button = division?.querySelector("button");
    button?.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    const computed = division ? getComputedStyle(division) : null;
    const divisionResult = {
      text: division?.textContent,
      width: division?.getBoundingClientRect().width,
      height: division?.getBoundingClientRect().height,
      left: division?.style.left,
      top: division?.style.top,
      background: computed?.backgroundColor,
      border: computed?.borderTopColor,
      overflow: computed?.overflow,
      disabled: button?.disabled,
      buttonLeft: button?.style.left,
      selected,
    };
    const marginModel = new BreraConsoleTest.ConsoleModel();
    marginModel.apply([{
      op: "division",
      x: 0,
      xPx: true,
      y: 0,
      yPx: true,
      width: 100,
      widthPx: true,
      height: 40,
      heightPx: true,
      depth: 0,
      color: null,
      relative: true,
      margin: [10, 10, 10, 10],
      marginPx: [true, true, true, true],
      padding: [],
      paddingPx: [],
      border: [],
      borderPx: [],
      radius: [],
      radiusPx: [],
      borderColors: [],
      head: "<div width='100px' height='40px' margin='10px'>",
      ops: [{ op: "text", text: "margin" }],
    }, { op: "newline" }]);
    renderer.render(marginModel.lines, null, false);
    const marginDivision = document.querySelector(".console-division");
    const marginStyle = marginDivision ? getComputedStyle(marginDivision) : null;
    const marginRect = marginDivision?.getBoundingClientRect();
    const marginResult = marginRect && marginStyle ? {
      width: marginRect.width,
      height: marginRect.height,
      outerWidth: marginRect.width +
        Number.parseFloat(marginStyle.marginLeft) + Number.parseFloat(marginStyle.marginRight),
      outerHeight: marginRect.height +
        Number.parseFloat(marginStyle.marginTop) + Number.parseFloat(marginStyle.marginBottom),
    } : null;
    const wrapMeasure = {
      columnWidth: 8,
      version: 0,
      measureSegment: (segment) => segment.text.length * 8,
      hasImageSize: () => false,
      setImageSize: () => false,
      clearImageSizes: () => undefined,
      refresh: () => undefined,
      dispose: () => undefined,
    };
    const wrappingDivisionModel = new BreraConsoleTest.ConsoleModel();
    wrappingDivisionModel.apply([{
      op: "division",
      x: 0,
      xPx: true,
      y: 0,
      yPx: true,
      width: 40,
      widthPx: true,
      height: 100,
      heightPx: true,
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
      head: "<div width='40px'>",
      ops: [{ op: "text", text: "ABCDEFGHIJKL" }],
    }, { op: "newline" }]);
    renderer.setWrapOptions({
      columns: 50,
      columnWidth: wrapMeasure.columnWidth,
      buttonWrap: false,
      compatiLinefeedAs1739: false,
      measure: wrapMeasure,
      measureSegment: wrapMeasure.measureSegment,
    });
    renderer.render(wrappingDivisionModel.lines, null, false);
    const wrappingDivisionRows = [
      ...document.querySelectorAll(".console-division .console-line"),
    ].map((line) => line.textContent);
    const noBreakModel = new BreraConsoleTest.ConsoleModel();
    noBreakModel.apply([
      { op: "noBreak", enabled: true },
      { op: "text", text: "012345678901234567890123456789" },
      { op: "noBreak", enabled: false },
      { op: "newline" },
    ]);
    renderer.render(noBreakModel.lines, null, false);
    const noBreakLine = document.querySelector(".console-line");
    const noBreakStyle = noBreakLine ? getComputedStyle(noBreakLine) : null;
    const noBreakResult = {
      whiteSpace: noBreakStyle?.whiteSpace,
      overflow: noBreakStyle?.overflow,
      overflowsWidth:
        noBreakLine !== null && noBreakLine.scrollWidth > noBreakLine.clientWidth,
    };
    const choiceModel = new BreraConsoleTest.ConsoleModel();
    choiceModel.apply([
      { op: "noBreak", enabled: true },
      { op: "button", label: "012345678901234567890123456789", value: { type: "int", value: 1 } },
      { op: "noBreak", enabled: false },
      { op: "newline" },
    ]);
    document.querySelector("#console").style.width = "100px";
    renderer.render(choiceModel.lines, "1", true);
    const noBreakChoice = document.querySelector(".console-line .console-choice");
    const noBreakChoiceRow = noBreakChoice?.parentElement;
    const noBreakChoiceResult = {
      wraps: noBreakChoiceRow !== null && noBreakChoiceRow !== undefined &&
        noBreakChoiceRow.getBoundingClientRect().height >
          Number.parseFloat(getComputedStyle(noBreakChoiceRow).lineHeight) * 1.5,
      whiteSpace: noBreakChoice ? getComputedStyle(noBreakChoice).whiteSpace : null,
      overflowWrap: noBreakChoice ? getComputedStyle(noBreakChoice).overflowWrap : null,
    };
    const wrappingModel = new BreraConsoleTest.ConsoleModel();
    wrappingModel.apply([
      { op: "button", label: "012345678901234567890123456789", value: { type: "int", value: 1 } },
      { op: "newline" },
    ]);
    renderer.render(wrappingModel.lines, "1", true);
    const wrappingChoice = document.querySelector(".console-line .console-choice");
    const wrappingChoiceRow = wrappingChoice?.parentElement;
    const wrappingChoiceResult = {
      wraps: wrappingChoiceRow !== null && wrappingChoiceRow !== undefined &&
        wrappingChoiceRow.getBoundingClientRect().height >
          Number.parseFloat(getComputedStyle(wrappingChoiceRow).lineHeight) * 1.5,
      whiteSpace: wrappingChoice ? getComputedStyle(wrappingChoice).whiteSpace : null,
      overflowWrap: wrappingChoice ? getComputedStyle(wrappingChoice).overflowWrap : null,
    };
    document.querySelector("#console").style.width = "400px";
    const unitModel = new BreraConsoleTest.ConsoleModel();
    unitModel.apply([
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
        buttonColor: 0xffffff,
        alt: "<shape>",
        value: null,
      },
      {
        op: "division",
        x: 50,
        xPx: false,
        y: 25,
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
        ops: [{ op: "text", text: "unit" }],
      },
      { op: "newline" },
    ]);
    document.querySelector("#console").style.fontSize = "32px";
    renderer.render(unitModel.lines, null, false);
    const unitRectangle = document.querySelector(".console-rectangle-fill");
    const unitDivision = document.querySelector(".console-division");
    const absoluteModel = new BreraConsoleTest.ConsoleModel();
    absoluteModel.apply([{
      op: "division",
      x: 10,
      xPx: true,
      y: 20,
      yPx: true,
      width: 80,
      widthPx: true,
      height: 40,
      heightPx: true,
      depth: 0,
      color: null,
      relative: false,
      margin: [],
      marginPx: [],
      padding: [],
      paddingPx: [],
      border: [],
      borderPx: [],
      radius: [],
      radiusPx: [],
      borderColors: [],
      head: "<div display='absolute' xpos='10px' ypos='20px' width='80px' height='40px'>",
      ops: [{ op: "text", text: "absolute" }],
    }, { op: "newline" }]);
    renderer.render(absoluteModel.lines, null, false);
    await new Promise((resolve) => requestAnimationFrame(() => resolve()));
    const absoluteDivision = document.querySelector(".console-division");
    const absoluteRect = absoluteDivision?.getBoundingClientRect();
    const consoleRect = document.querySelector("#console")?.getBoundingClientRect();
    const absoluteResult = absoluteRect && consoleRect ? {
      left: absoluteRect.left,
      top: absoluteRect.top,
      expectedLeft: consoleRect.left + 10,
      expectedTop: consoleRect.bottom - 20 - absoluteRect.height,
    } : null;
    const beforeResize = absoluteRect?.toJSON();
    const consoleElement = document.querySelector("#console");
    if (consoleElement) consoleElement.style.left = "140px";
    await new Promise((resolve) => requestAnimationFrame(() => resolve()));
    const afterMove = document.querySelector(".console-division")?.getBoundingClientRect();
    const island = document.createElement("section");
    island.className = "console-island";
    island.style.cssText =
      "left:220px;top:80px;width:400px;height:300px;padding:0;border:0";
    document.body.append(island);
    const islandRenderer = new BreraConsoleTest.ConsoleRenderer(island);
    islandRenderer.render(absoluteModel.lines, null, false);
    await new Promise((resolve) => requestAnimationFrame(() => resolve()));
    const islandDivision = island.querySelector(".console-division");
    const islandRect = island.getBoundingClientRect();
    const islandDivisionRect = islandDivision?.getBoundingClientRect();
    const islandAbsolute = islandDivisionRect ? {
      left: islandDivisionRect.left,
      top: islandDivisionRect.top,
      expectedLeft: islandRect.left + 10,
      expectedTop: islandRect.bottom - 20 - islandDivisionRect.height,
    } : null;
    return {
      ...divisionResult,
      margin: marginResult,
      noBreakWhiteSpace: noBreakResult.whiteSpace,
      noBreakOverflow: noBreakResult.overflow,
      noBreakOverflowsWidth: noBreakResult.overflowsWidth,
      noBreakChoice: noBreakChoiceResult,
      wrappingChoice: wrappingChoiceResult,
      wrappingDivisionRows,
      unitRectangle: unitRectangle && [
        unitRectangle.style.width,
        unitRectangle.style.height,
      ],
      unitDivision: unitDivision && [
        unitDivision.style.left,
        unitDivision.style.top,
        unitDivision.style.width,
        unitDivision.style.height,
      ],
      absolute: absoluteResult,
      islandAbsolute,
      movedBy: beforeResize && afterMove ? afterMove.left - beforeResize.left : null,
    };
  });
  assert.deepEqual(result, {
    text: "childpick",
    width: 80,
    height: 40,
    left: "4px",
    top: "3px",
    background: "rgb(80, 48, 48)",
    border: "rgb(17, 34, 51)",
    overflow: "hidden",
    disabled: false,
    buttonLeft: "1.8px",
    selected: ["7"],
    margin: {
      width: 80,
      height: 20,
      outerWidth: 100,
      outerHeight: 40,
    },
    noBreakWhiteSpace: "pre",
    noBreakOverflow: "clip visible",
    noBreakOverflowsWidth: false,
    noBreakChoice: {
      wraps: false,
      whiteSpace: "pre",
      overflowWrap: "normal",
    },
    wrappingChoice: {
      wraps: true,
      whiteSpace: "pre-wrap",
      overflowWrap: "anywhere",
    },
    wrappingDivisionRows: ["ABCDE", "FGHIJ", "KL"],
    unitRectangle: ["32px", "32px"],
    unitDivision: ["16px", "8px", "32px", "32px"],
    absolute: {
      left: 110,
      top: 390,
      expectedLeft: 110,
      expectedTop: 390,
    },
    islandAbsolute: {
      left: 230,
      top: 320,
      expectedLeft: 230,
      expectedTop: 320,
    },
    movedBy: 40,
  });
  const depthPage = await browser.newPage({ viewport: { width: 400, height: 400 }, deviceScaleFactor: 1 });
  try {
    for (const [cbgDepth, expected] of [[-1, [255, 0, 0]], [-2, [255, 0, 0]], [-3, [0, 0, 255]]]) {
      await depthPage.setContent(`<!doctype html><style>${style}</style><section class="playfield" style="position:absolute;left:0;top:0;width:300px;height:300px"><canvas class="gfx-overlay"></canvas><section class="console" style="width:200px;height:200px;padding:0;border:0"></section><canvas class="gfx-overlay gfx-overlay-front"></canvas></section>`);
      await depthPage.addScriptTag({ path: bundle });
      await depthPage.evaluate(async (depth) => {
        const consoleElement = document.querySelector(".console");
        const host = new BreraConsoleTest.ProjectHost({ kind: "http", capabilities: { list: true, read: true, write: false, delete: false }, identity: "depth", writable: false, async list() { return []; }, async readFile() { return null; } }, () => true);
        const model = new BreraConsoleTest.ConsoleModel();
        const renderer = new BreraConsoleTest.ConsoleRenderer(consoleElement);
        const background = new BreraConsoleTest.ClientBackgroundRenderer(document.querySelector(".gfx-overlay"), document.querySelector(".gfx-overlay-front"), consoleElement, host);
        const int = (value) => ({ type: "int", value });
        await host.graphics("create", [int(1), int(100), int(100)]);
        await host.graphics("clear", [int(1), int(0xff0000ff)]);
        await host.graphics("cbgSetGraphics", [int(1), int(0), int(0), int(depth)]);
        model.apply([{ op: "division", x: 0, xPx: true, y: 0, yPx: true, width: 100, widthPx: true, height: 100, heightPx: true, depth: -2, color: 0xff0000, relative: false, margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>", ops: [] }, { op: "newline" }]);
        renderer.render(model.lines);
        background.syncDepths();
        window.depthTest = { host, background, renderer, model };
      }, cbgDepth);
      await depthPage.waitForSelector(".gfx-depth-plane");
      await depthPage.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      const bounds = await depthPage.locator(".console-division").boundingBox();
      const screenshot = await depthPage.screenshot();
      const pixel = await depthPage.evaluate(async ({ bytes, x, y }) => {
        const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${bytes}`)).blob());
        const canvas = document.createElement("canvas");
        canvas.width = image.width;
        canvas.height = image.height;
        const context = canvas.getContext("2d");
        context.drawImage(image, 0, 0);
        return [...context.getImageData(x, y, 1, 1).data].slice(0, 3);
      }, { bytes: screenshot.toString("base64"), x: Math.floor(bounds.x + 50), y: Math.floor(bounds.y + 50) });
      assert.deepEqual(pixel, expected, `CBG depth ${cbgDepth}`);
      const budget = await depthPage.evaluate(async () => {
        const previous = document.querySelector(".gfx-depth-plane");
        let published = false;
        let error = "";
        try {
          await window.depthTest.host.renderClientBackgroundPlanes([0, -2], 200, -1, () => true, new AbortController().signal, { width: 200, height: 200, scale: 1 }, 67_108_864, () => { published = true; });
        } catch (cause) { error = String(cause); }
        return { published, retained: previous.isConnected, error };
      });
      assert.equal(budget.published, false);
      assert.equal(budget.retained, true);
      assert.match(budget.error, /plane pixel limit/);
      if (cbgDepth === -1) {
        await depthPage.evaluate(() => {
          const { renderer, background } = window.depthTest;
          const blank = new BreraConsoleTest.ConsoleModel();
          blank.apply([{ op: "text", text: "plain" }, { op: "newline" }]);
          renderer.render(blank.lines);
          background.syncDepths();
        });
        await depthPage.waitForFunction(() => !document.querySelector(".gfx-depth-plane") && document.querySelector(".gfx-overlay-front").style.visibility !== "hidden");
        await depthPage.evaluate(() => {
          const { host, renderer, model, background } = window.depthTest;
          const render = host.renderClientBackgroundPlanes.bind(host);
          host.renderClientBackgroundPlanes = async (...args) => {
            window.depthStarted = true;
            await new Promise((resolve) => { window.releaseDepth = resolve; });
            return render(...args);
          };
          renderer.render(model.lines);
          background.syncDepths();
        });
        await depthPage.waitForFunction(() => window.depthStarted === true);
        assert.equal(await depthPage.locator(".gfx-depth-plane").count(), 0);
        assert.notEqual(await depthPage.locator(".gfx-overlay-front").evaluate((canvas) => canvas.style.visibility), "hidden");
        await depthPage.evaluate(() => window.releaseDepth());
        await depthPage.waitForSelector(".gfx-depth-plane");
      }
      if (cbgDepth === -3) {
        await depthPage.evaluate(async () => {
          const host = window.depthTest.host;
          const int = (value) => ({ type: "int", value });
          const str = (value) => ({ type: "string", value });
          await host.graphics("cbgClear", []);
          await host.graphics("spriteCreate", [str("offset"), int(1)]);
          await host.graphics("spriteMove", [str("offset"), int(50), int(0)]);
          await host.graphics("cbgSetSprite", [str("offset"), int(0), int(0), int(-3)]);
        });
        await depthPage.waitForFunction(() => document.querySelector(".gfx-depth-plane")?.width === 150);
        const screenshot = await depthPage.screenshot();
        const offsetPixel = await depthPage.evaluate(async (bytes) => {
          const rect = document.querySelector(".console").getBoundingClientRect();
          const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${bytes}`)).blob());
          const canvas = document.createElement("canvas");
          canvas.width = image.width;
          canvas.height = image.height;
          const context = canvas.getContext("2d");
          context.drawImage(image, 0, 0);
          return [...context.getImageData(Math.floor(rect.left + 125), Math.floor(rect.bottom - 50), 1, 1).data].slice(0, 3);
        }, screenshot.toString("base64"));
        assert.deepEqual(offsetPixel, [0, 0, 255]);
      }
      await depthPage.evaluate(() => { window.depthTest.background.dispose(); window.depthTest.host.dispose(); });
    }
    for (const separateRows of [false, true]) {
      for (const reverse of [false, true]) {
        await depthPage.setContent(`<!doctype html><style>${style}</style><section class="console" style="position:absolute;left:100px;top:100px;width:200px;height:200px;padding:0;border:0"></section>`);
        await depthPage.addScriptTag({ path: bundle });
        await depthPage.evaluate(({ separateRows, reverse }) => {
          const consoleElement = document.querySelector(".console");
          const model = new BreraConsoleTest.ConsoleModel();
          const renderer = new BreraConsoleTest.ConsoleRenderer(consoleElement);
          const division = (depth, color) => ({ op: "division", x: 0, xPx: true, y: 0, yPx: true, width: 100, widthPx: true, height: 100, heightPx: true, depth, color, relative: false, margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>", ops: [] });
          const layers = [division(-1, 0xff0000), division(-2, 0x0000ff)];
          if (reverse) layers.reverse();
          model.apply(separateRows ? [layers[0], { op: "newline" }, layers[1], { op: "newline" }] : [...layers, { op: "newline" }]);
          renderer.render(model.lines);
        }, { separateRows, reverse });
        await depthPage.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
        const topColor = await depthPage.evaluate(() => {
          const rect = document.querySelector(".console-division").getBoundingClientRect();
          const top = document.elementFromPoint(rect.left + 50, rect.top + 50);
          return getComputedStyle(top).backgroundColor;
        });
        assert.equal(topColor, "rgb(0, 0, 255)", `rows=${separateRows} reverse=${reverse}`);
      }
    }
    await depthPage.setContent(`<!doctype html><style>${style}</style><section class="console" style="position:absolute;left:100px;top:100px;width:200px;height:200px;padding:0;border:0"></section>`);
    await depthPage.addScriptTag({ path: bundle });
    const zeroDepth = await depthPage.evaluate(async () => {
      const model = new BreraConsoleTest.ConsoleModel();
      const renderer = new BreraConsoleTest.ConsoleRenderer(document.querySelector(".console"), { onInput(value) { window.coveredChoice = value; return true; } });
      window.coveredEvents = [];
      window.coveredInput = new BreraConsoleTest.InputState(window, document.querySelector(".console"), (event) => window.coveredEvents.push(event));
      model.apply([{ op: "division", x: 0, xPx: true, y: 0, yPx: true, width: 100, widthPx: true, height: 100, heightPx: true, depth: 0, color: 0x0000ff, relative: false, margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>", ops: [] }, { op: "newline" }, { op: "button", label: "[1] choice", value: { type: "int", value: 1 } }, { op: "newline" }]);
      model.activateChoices(1, true);
      renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
      await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      const rect = document.querySelector(".console-choice").getBoundingClientRect();
      const x = rect.left + rect.width / 2;
      const y = rect.top + rect.height / 2;
      return { covered: document.elementFromPoint(x, y)?.classList.contains("console-division"), x, y };
    });
    assert.equal(zeroDepth.covered, true);
    await depthPage.mouse.move(zeroDepth.x, zeroDepth.y);
    assert.equal(await depthPage.evaluate(() => window.coveredInput.hoveredButton()), "1");
    assert.equal(await depthPage.locator(".console-choice").evaluate((choice) => choice.classList.contains("choice-pointing")), true);
    await depthPage.mouse.click(zeroDepth.x, zeroDepth.y);
    assert.equal(await depthPage.evaluate(() => window.coveredChoice), "1");
    await depthPage.evaluate(() => window.coveredInput.setClientBackground({ buttonAt: () => 11, select() {} }));
    await depthPage.mouse.move(zeroDepth.x + 1, zeroDepth.y);
    assert.equal(await depthPage.evaluate(() => window.coveredInput.hoveredButton()), "");
    assert.equal(await depthPage.locator(".console-choice").evaluate((choice) => choice.classList.contains("choice-pointing")), false);
    await depthPage.mouse.click(zeroDepth.x + 1, zeroDepth.y);
    assert.equal(await depthPage.evaluate(() => window.coveredEvents.filter((event) => event.eventType === 1).at(-1).mapColor), 11);
    await depthPage.evaluate(() => window.coveredInput.dispose());
    await depthPage.setContent(`<!doctype html><style>${style}</style><section class="console" style="position:absolute;left:100px;top:100px;width:200px;height:200px;padding:0;border:0"></section>`);
    await depthPage.addScriptTag({ path: bundle });
    await depthPage.evaluate(() => {
      const model = new BreraConsoleTest.ConsoleModel();
      const renderer = new BreraConsoleTest.ConsoleRenderer(document.querySelector(".console"), { onInput(value) { window.depthChoice = value; return true; } });
      model.apply([{ op: "division", x: -25, xPx: true, y: 0, yPx: true, width: 100, widthPx: true, height: 100, heightPx: true, depth: -2, color: 0xff0000, relative: false, margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>", ops: [{ op: "button", label: "[1] Select this choice", value: { type: "int", value: 1 } }] }, { op: "newline" }]);
      model.activateChoices(1, true);
      renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    });
    await depthPage.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    const clipping = await depthPage.evaluate(() => {
      const viewport = document.querySelector(".console").getBoundingClientRect();
      const division = document.querySelector(".console-division").getBoundingClientRect();
      const outside = document.elementFromPoint(viewport.left - 5, division.top + 10);
      const button = document.querySelector(".console-division .console-choice");
      const rect = button.getBoundingClientRect();
      return { outside: outside?.closest(".console-division") !== null, x: Math.max(viewport.left + 1, rect.left + 1), y: rect.top + rect.height / 2 };
    });
    assert.equal(clipping.outside, false);
    await depthPage.mouse.click(clipping.x, clipping.y);
    assert.equal(await depthPage.evaluate(() => window.depthChoice), "1");
    const scrollReads = await depthPage.evaluate(() => {
      const original = Element.prototype.getBoundingClientRect;
      let reads = 0;
      Element.prototype.getBoundingClientRect = function() { reads += 1; return original.call(this); };
      try { document.querySelector(".console").dispatchEvent(new Event("scroll")); }
      finally { Element.prototype.getBoundingClientRect = original; }
      return reads;
    });
    assert.equal(scrollReads, 0);
    await depthPage.setContent(`<!doctype html><style>${style}</style><section class="console" style="position:absolute;left:100px;top:100px;width:200px;height:200px;padding:0;border:0"></section>`);
    await depthPage.addScriptTag({ path: bundle });
    await depthPage.evaluate(() => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 2;
      const context = canvas.getContext("2d");
      context.fillStyle = "#123456";
      context.fillRect(0, 0, 2, 2);
      const model = new BreraConsoleTest.ConsoleModel();
      model.apply([
        { op: "buttonGroup", value: { type: "int", value: 7 } },
        { op: "image", source: "image", mappingSource: "map", buttonSource: null, height: 80, heightPx: true, width: 80, widthPx: true, y: 0, yPx: true, alt: "image" },
        { op: "buttonGroup", value: null }, { op: "newline" },
        { op: "division", x: 0, xPx: true, y: 0, yPx: true, width: 100, widthPx: true, height: 100, heightPx: true, depth: -2, color: null, relative: false, margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [], radius: [], radiusPx: [], borderColors: [], head: "<div>", ops: [] },
        { op: "newline" },
      ]);
      model.activateChoices(7, true);
      const renderer = new BreraConsoleTest.ConsoleRenderer(document.querySelector(".console"), {
        onInput(value, _event, color) { window.coveredMappedChoice = color.then((mapped) => [value, mapped]); return true; },
      });
      renderer.setImageResolver(async () => ({ url: canvas.toDataURL(), width: 2, height: 2, x: 0, y: 0 }));
      renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    });
    await depthPage.waitForFunction(() => document.querySelector(".console-image img")?.style.visibility === "visible");
    const mappedRect = await depthPage.locator(".console-image img").boundingBox();
    await depthPage.mouse.click(mappedRect.x + mappedRect.width / 2, mappedRect.y + mappedRect.height / 2);
    assert.deepEqual(await depthPage.evaluate(() => window.coveredMappedChoice), ["7", 0x123456]);
  } finally {
    await depthPage.close();
  }
} finally {
  await browser.close();
}

console.log("HTML division browser ok");
