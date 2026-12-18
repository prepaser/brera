import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/html-island-browser.js";
await build({
  stdin: {
    contents:
      'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts"; export { ClientBackgroundRenderer } from "./web/runtime/client-background.ts";',
    resolveDir: process.cwd(),
    sourcefile: "html-island-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraConsoleTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<!doctype html><section id='island'></section>");
  await page.addStyleTag({ content: await readFile("runtime/style.css", "utf8") });
  const sharedTypography = await page.evaluate(() => {
    const host = document.createElement("div");
    host.style.setProperty("--emuera-font-family", '"Shared Test Font", monospace');
    host.style.setProperty("--emuera-font-size", "21px");
    host.style.setProperty("--emuera-line-height", "27px");
    host.style.setProperty("--emuera-foreground", "rgb(1 2 3)");
    const normal = document.createElement("section");
    normal.className = "console emuera-sized";
    const island = document.createElement("section");
    island.className = "console-island";
    host.append(normal, island);
    document.body.append(host);
    const styles = [normal, island].map((element) => {
      const style = getComputedStyle(element);
      return {
        fontFamily: style.fontFamily,
        fontSize: style.fontSize,
        lineHeight: style.lineHeight,
        color: style.color,
      };
    });
    host.remove();
    return styles;
  });
  assert.deepEqual(sharedTypography[0], sharedTypography[1]);
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    const selected = [];
    const model = new BreraConsoleTest.ConsoleModel();
    const renderer = new BreraConsoleTest.ConsoleRenderer(
      document.querySelector("#island"),
      {
        onInput: (value, event, mapColor) => {
          void mapColor.then((color) => selected.push([value, event.button, color]));
          return true;
        },
      },
    );
    renderer.setImageResolver(async () => {
      const canvas = document.createElement("canvas");
      canvas.width = 4;
      canvas.height = 4;
      const context = canvas.getContext("2d");
      context.fillStyle = "rgb(12, 34, 56)";
      context.fillRect(0, 0, 4, 4);
      return {
        url: canvas.toDataURL(),
        width: 4,
        height: 4,
        x: 0,
        y: 0,
      };
    });
    model.apply([
      {
        op: "htmlIsland",
        ops: [
          { op: "color", rgb: 0xff00aa },
          { op: "text", text: "overlay" },
          { op: "button", label: "pick", value: { type: "int", value: 7 } },
          {
            op: "image",
            source: "normal",
            buttonSource: null,
            mappingSource: "mask",
            height: 24,
            heightPx: true,
            width: 24,
            widthPx: true,
            y: 0,
            yPx: false,
            alt: "<img src='normal' srcm='mask' width='24px' height='24px'>",
            value: { type: "int", value: 8 },
          },
        ],
      },
    ]);
    model.activateChoices(4, true);
    renderer.render(
      model.islandLines,
      model.activeChoiceGeneration,
      model.choicesClickable,
    );
    const [button, imageButton] = document.querySelectorAll("button");
    button?.click();
    await new Promise((resolve) => setTimeout(resolve, 0));
    document.querySelector("#island")?.dispatchEvent(
      new MouseEvent("contextmenu", { bubbles: true, button: 2 }),
    );
    const deadline = performance.now() + 5000;
    while (!imageButton?.querySelector("img") && performance.now() < deadline) {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    }
    await imageButton?.querySelector("img")?.decode();
    const waitForSelection = async (count) => {
      const until = performance.now() + 5000;
      while (selected.length < count && performance.now() < until) {
        await new Promise((resolve) => setTimeout(resolve, 5));
      }
    };
    const rect = imageButton?.querySelector("img")?.getBoundingClientRect();
    imageButton?.dispatchEvent(
      new MouseEvent("click", {
        bubbles: true,
        clientX: (rect?.left ?? 0) + (rect?.width ?? 0) / 2,
        clientY: (rect?.top ?? 0) + (rect?.height ?? 0) / 2,
      }),
    );
    await waitForSelection(3);
    imageButton?.dispatchEvent(
      new MouseEvent("click", {
        bubbles: true,
        clientX: (rect?.left ?? 0) + 1,
        clientY: (rect?.top ?? 0) + 1,
      }),
    );
    await waitForSelection(4);
    imageButton?.dispatchEvent(
      new MouseEvent("click", {
        bubbles: true,
        clientX: Math.floor(rect?.left ?? 0) - 1,
        clientY: (rect?.top ?? 0) + 1,
      }),
    );
    await waitForSelection(5);
    const before = {
      text: document.querySelector("#island")?.textContent,
      color: document.querySelector("#island span")?.style.color,
      disabled: button?.disabled,
      selected,
    };
    renderer.render(model.islandLines, model.activeChoiceGeneration, false);
    const disabledWithSameGeneration = document.querySelector("button")?.disabled;
    renderer.render(model.islandLines, model.activeChoiceGeneration, true);
    const enabledAgainWithSameGeneration = !document.querySelector("button")?.disabled;
    model.apply([{ op: "htmlIslandClear" }]);
    renderer.render(model.islandLines);
    return {
      before,
      disabledWithSameGeneration,
      enabledAgainWithSameGeneration,
      after: document.querySelector("#island")?.textContent,
    };
  });
  assert.deepEqual(result, {
    before: {
      text: "overlaypick",
      color: "rgb(255, 0, 170)",
      disabled: false,
      selected: [
        ["7", 0, 0],
        [null, 2, 0],
        ["8", 0, 795192],
        ["8", 0, 795192],
        ["8", 0, 0],
      ],
    },
    disabledWithSameGeneration: true,
    enabledAgainWithSameGeneration: true,
    after: "",
  });
  const hoverImageLayout = await page.evaluate(async () => {
    const output = document.createElement("section");
    document.body.append(output);
    let finishHover;
    const normal = {
      url: "normal.png",
      width: 10,
      height: 10,
      x: 0,
      y: 0,
    };
    const hover = {
      url: "hover.png",
      width: 20,
      height: 10,
      x: 0,
      y: 0,
    };
    const renderer = new BreraConsoleTest.ConsoleRenderer(output);
    renderer.setImageResolver((name) =>
      name === "normal"
        ? Promise.resolve(normal)
        : new Promise((resolve) => {
            finishHover = () => resolve(hover);
          }),
    );
    renderer.render([{
      id: 1,
      text: "",
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [{
        text: "",
        image: {
          source: "normal",
          buttonSource: "hover",
          height: 20,
          heightPx: true,
          width: 0,
          widthPx: true,
          y: 0,
          yPx: true,
        },
      }],
    }]);
    while (!finishHover) await Promise.resolve();
    const element = output.querySelector(".console-image");
    Object.defineProperty(element, "matches", {
      configurable: true,
      value: (selector) => selector === ":hover",
    });
    const beforeWidth = element.style.width;
    finishHover();
    await Promise.resolve();
    await Promise.resolve();
    const delayedSource = element.querySelector("img")?.getAttribute("src");
    element.dispatchEvent(new PointerEvent("pointerleave"));
    element.dispatchEvent(new PointerEvent("pointerenter"));
    const result = {
      beforeWidth,
      hoverWidth: element.style.width,
      imageWidth: element.querySelector("img")?.style.width,
      delayedSource,
      enteredSource: element.querySelector("img")?.getAttribute("src"),
    };
    output.remove();
    return result;
  });
  assert.deepEqual(hoverImageLayout, {
    beforeWidth: "20px",
    hoverWidth: "20px",
    imageWidth: "20px",
    delayedSource: "hover.png",
    enteredSource: "hover.png",
  });
  const imageLifetimes = await page.evaluate(async () => {
    const output = document.createElement("section");
    document.body.append(output);
    const timers = new Map();
    const nativeSetTimeout = window.setTimeout;
    const nativeClearTimeout = window.clearTimeout;
    let nextTimer = 0;
    window.setTimeout = (callback, delay) => {
      const id = ++nextTimer;
      timers.set(id, { callback, delay });
      return id;
    };
    window.clearTimeout = (id) => timers.delete(id);
    const line = {
      id: 1,
      text: "",
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [{
        text: "",
        image: {
          source: "animated",
          height: 10,
          heightPx: true,
          width: 10,
          widthPx: true,
          y: 0,
          yPx: true,
        },
      }],
    };
    const frames = {
      width: 1,
      height: 1,
      x: 0,
      y: 0,
      frames: [
        { url: "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==", width: 1, height: 1, x: 0, y: 0, delay: 0x7fffffff },
        { url: "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==", width: 1, height: 1, x: 0, y: 0, delay: 0x7fffffff },
      ],
    };
    try {
      const renderer = new BreraConsoleTest.ConsoleRenderer(output);
      renderer.setImageResolver(async () => frames);
      renderer.setAnimationInterval(10);
      renderer.render([line]);
      await Promise.resolve();
      const activeTimers = timers.size;
      renderer.setAnimationInterval(null);
      renderer.render([line]);
      await Promise.resolve();
      let resolveImage;
      const staleRenderer = new BreraConsoleTest.ConsoleRenderer(output);
      staleRenderer.setImageResolver(
        () => new Promise((resolve) => {
          resolveImage = () => resolve(frames);
        }),
      );
      staleRenderer.setAnimationInterval(10);
      staleRenderer.render([line]);
      staleRenderer.render([]);
      resolveImage();
      await Promise.resolve();
      return {
        activeTimers,
        staleTimers: timers.size,
        disconnectedTimers: timers.size,
      };
    } finally {
      window.setTimeout = nativeSetTimeout;
      window.clearTimeout = nativeClearTimeout;
      output.remove();
    }
  });
  assert.deepEqual(imageLifetimes, {
    activeTimers: 1,
    staleTimers: 0,
    disconnectedTimers: 0,
  });
  await page.setViewportSize({ width: 800, height: 600 });
  const overlayLayout = await page.evaluate(async () => {
    const playfield = document.createElement("section");
    playfield.style.cssText =
      "position:relative;width:500px;height:300px;margin:0 auto;box-sizing:border-box";
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    for (const canvas of [back, front]) canvas.style.position = "absolute";
    const consoleElement = document.createElement("section");
    consoleElement.style.cssText =
      "position:absolute;left:140px;top:60px;width:200px;height:100px;" +
      "box-sizing:border-box;border:2px solid transparent;padding:5px 7px;" +
      "font:23px/29px monospace;color:rgb(1, 2, 3)";
    const island = document.createElement("section");
    island.className = "console-island";
    island.style.position = "absolute";
    playfield.append(back, consoleElement, front, island);
    document.body.append(playfield);
    const host = {
      setClientBackgroundInvalidator() {},
      clientBackgroundTooltip: () => "",
      clientBackgroundButtonAt: () => -1,
      renderClientBackground: async () => null,
      hasClientBackgroundBehind: () => false,
      hasClientBackground: () => false,
    };
    const renderer = new BreraConsoleTest.ClientBackgroundRenderer(
      back,
      front,
      consoleElement,
      host,
    );
    await new Promise((resolve) => requestAnimationFrame(() => resolve()));
    const consoleRect = consoleElement.getBoundingClientRect();
    const backRect = back.getBoundingClientRect();
    const islandRect = island.getBoundingClientRect();
    const islandComputed = getComputedStyle(island);
    const result = {
      clientOrigin: [
        consoleRect.left + consoleElement.clientLeft,
        consoleRect.top + consoleElement.clientTop,
      ],
      clientSize: [consoleElement.clientWidth, consoleElement.clientHeight],
      canvas: [backRect.left, backRect.top, backRect.width, backRect.height],
      island: [islandRect.left, islandRect.top, islandRect.width, islandRect.height],
      fontSize: islandComputed.fontSize,
      lineHeight: islandComputed.lineHeight,
      color: islandComputed.color,
      padding: islandComputed.padding,
    };
    renderer.dispose();
    playfield.remove();
    return result;
  });
  assert.deepEqual(overlayLayout.canvas, [
    ...overlayLayout.clientOrigin,
    ...overlayLayout.clientSize,
  ]);
  assert.deepEqual(overlayLayout.island, [
    ...overlayLayout.clientOrigin,
    ...overlayLayout.clientSize,
  ]);
  assert.equal(overlayLayout.fontSize, "23px");
  assert.equal(overlayLayout.lineHeight, "29px");
  assert.equal(overlayLayout.color, "rgb(1, 2, 3)");
  assert.equal(overlayLayout.padding, "5px 7px");

  await page.evaluate(() => {
    const playfield = document.createElement("section");
    playfield.style.cssText =
      "position:relative;width:500px;height:100px;box-sizing:border-box";
    const back = document.createElement("canvas");
    const front = document.createElement("canvas");
    for (const canvas of [back, front]) canvas.style.position = "absolute";
    const consoleElement = document.createElement("section");
    consoleElement.style.cssText =
      "position:absolute;left:calc(10vw + 20px);top:10px;width:200px;height:60px";
    playfield.append(back, consoleElement, front);
    document.body.append(playfield);
    globalThis.viewportOverlayRenderer = new BreraConsoleTest.ClientBackgroundRenderer(
      back,
      front,
      consoleElement,
      {
        setClientBackgroundInvalidator() {},
        clientBackgroundTooltip: () => "",
        clientBackgroundButtonAt: () => -1,
        renderClientBackground: async () => null,
        hasClientBackgroundBehind: () => false,
        hasClientBackground: () => false,
      },
    );
    globalThis.viewportOverlayElements = { back, consoleElement, playfield };
  });
  await page.setViewportSize({ width: 1000, height: 600 });
  await page.evaluate(() => globalThis.dispatchEvent(new Event("resize")));
  const resizedOverlayLayout = await page.evaluate(() => {
    const { back, consoleElement, playfield } = globalThis.viewportOverlayElements;
    const consoleRect = consoleElement.getBoundingClientRect();
    const backRect = back.getBoundingClientRect();
    const result = {
      expected: [
        consoleRect.left + consoleElement.clientLeft,
        consoleRect.top + consoleElement.clientTop,
        consoleElement.clientWidth,
        consoleElement.clientHeight,
      ],
      actual: [backRect.left, backRect.top, backRect.width, backRect.height],
    };
    globalThis.viewportOverlayRenderer.dispose();
    playfield.remove();
    return result;
  });
  for (let index = 0; index < resizedOverlayLayout.expected.length; index += 1) {
    assert.ok(
      Math.abs(resizedOverlayLayout.expected[index] - resizedOverlayLayout.actual[index]) < 0.5,
      `overlay layout mismatch at ${index}: ${JSON.stringify(resizedOverlayLayout)}`,
    );
  }
  async function openProject(source, name) {
    const runtimePage = await browser.newPage();
    try {
      await runtimePage.goto(new URL("../brera.html", import.meta.url).href);
      await runtimePage.evaluate(({ source, name }) => {
        const file = { kind: "file", name: "MAIN.ERB", async getFile() { return new File([source], this.name, { lastModified: 1 }); } };
        window.showDirectoryPicker = async () => ({
          kind: "directory", name,
          async getFileHandle(name) { if (name === file.name) return file; throw new DOMException("missing", "NotFoundError"); },
          async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
          async *entries() { yield [file.name, file]; },
        });
      }, { source, name });
      await runtimePage.locator("#select-folder").click();
      await runtimePage.locator("#start-project").click();
      return runtimePage;
    } catch (error) {
      await runtimePage.close();
      throw error;
    }
  }

  for (const [source, before, after] of [
    ["PRINTL before-marker\nREDRAW 0\nPRINTL after-marker", true, false],
    ["REDRAW 0\nPRINTL before-marker\nREDRAW 2\nPRINTL after-marker", true, false],
    ["REDRAW 0\nPRINTL before-marker\nREDRAW 3\nPRINTL after-marker", true, true],
    ['REDRAW 0\nPRINTL before-marker\nHTML_PRINT_ISLAND "island-marker"', false, false],
    ["REDRAW 0\nPRINTL before-marker\nHTML_PRINT_ISLAND_CLEAR", false, false],
  ]) {
    const runtimePage = await openProject(`@SYSTEM_TITLE\n${source}\nWHILE 1\nWEND\n`, "redraw-test");
    try {
      await runtimePage.waitForFunction(() => Number(document.querySelector("#status")?.dataset.executionProgress) > 5);
      await runtimePage.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      const displayed = await runtimePage.locator("#console").innerText();
      assert.equal(displayed.includes("before-marker"), before, source);
      assert.equal(displayed.includes("after-marker"), after, source);
      if (!before) assert.equal(await runtimePage.locator("#console-island").innerText(), "", source);
    } finally { await runtimePage.close(); }
  }
  for (const [source, expected] of [
    ["REDRAW 0\nCBGSETG 1,0,0,-1", [0, 0, 0, 0]],
    ["REDRAW 0\nCBGSETG 1,0,0,-1\nREDRAW 2\nGCLEAR 1,0xFFFF0000", [0, 0, 255, 255]],
  ]) {
    const runtimePage = await openProject(`@SYSTEM_TITLE\nGCREATE 1,100,100\nGCLEAR 1,0xFF0000FF\n${source}\nWHILE 1\nWEND\n`, "redraw-background-test");
    try {
      await runtimePage.waitForFunction(() => Number(document.querySelector("#status")?.dataset.executionProgress) > 5);
      await runtimePage.evaluate(() => new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve))));
      const pixel = await runtimePage.evaluate(() => {
        const canvas = document.querySelector("#gfx-overlay-front");
        return [...canvas.getContext("2d").getImageData(50, canvas.height - 50, 1, 1).data];
      });
      assert.deepEqual(pixel, expected, source);
    } finally { await runtimePage.close(); }
  }
  for (const [map, expected] of [[false, "7"], [true, "11"]]) {
    const mapping = map ? "GCREATE 10,100,100\nGCLEAR 10,0xFF00000B\nCBGSETBMAPG 10\n" : "";
    const source = `@SYSTEM_TITLE\n${mapping}PRINTBUTTON "choose",7\nPRINTL\nHTML_PRINT "<div rect='0px,0px,300px,100px' depth='-2' display='absolute'></div><div rect='400px,0px,1px,100px' depth='0' display='absolute'></div>"\nINPUT\nPRINTFORML result={RESULT}\nINPUT\nRETURN\n`;
    const runtimePage = await openProject(source, "division-choice-test");
    try {
      await runtimePage.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
      const button = await runtimePage.locator(".console-choice").boundingBox();
      assert.ok(button);
      await runtimePage.mouse.click(button.x + button.width / 2, button.y + button.height / 2);
      await runtimePage.waitForFunction(value => document.querySelector("#console")?.textContent?.includes(`result=${value}`), expected);
    } finally { await runtimePage.close(); }
  }
} finally {
  await browser.close();
}

console.log("HTML island browser ok");
