import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-image-scroll-browser.js";
await build({
  stdin: {
    contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts"; export { consoleImageFramePlacement } from "./web/runtime/console-image-geometry.ts";',
    resolveDir: process.cwd(),
    sourcefile: "console-image-scroll-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraImageScrollTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent(`
    <style>
      #console { display:flex; flex-direction:column; width:400px; height:200px; overflow:auto; font:16px/20px monospace; }
      .console-line { flex:0 0 auto; min-height:20px; }
      .console-image { display:inline-block; position:relative; vertical-align:top; line-height:0; }
      .console-image > img { display:block; position:absolute; left:0; top:0; }
    </style>
    <section id="console" class="console"></section>
  `);
  await page.addScriptTag({ path: bundle });
  const framePlacements = await page.evaluate(() => ({
    normal: BreraImageScrollTest.consoleImageFramePlacement(
      100, 100, 10, 20, 20, 30, 100, 100, false, false,
    ),
    flipX: BreraImageScrollTest.consoleImageFramePlacement(
      100, 100, 10, 20, 20, 30, 100, 100, true, false,
    ),
    flipY: BreraImageScrollTest.consoleImageFramePlacement(
      100, 100, 10, 20, 20, 30, 100, 100, false, true,
    ),
    flipBoth: BreraImageScrollTest.consoleImageFramePlacement(
      100, 100, 10, 20, 20, 30, 100, 100, true, true,
    ),
    full: BreraImageScrollTest.consoleImageFramePlacement(
      100, 100, 0, 0, 100, 100, 100, 100, true, true,
    ),
  }));
  assert.deepEqual(framePlacements, {
    normal: { x: 10, y: 20, width: 20, height: 30 },
    flipX: { x: 70, y: 20, width: 20, height: 30 },
    flipY: { x: 10, y: 50, width: 20, height: 30 },
    flipBoth: { x: 70, y: 50, width: 20, height: 30 },
    full: { x: 0, y: 0, width: 100, height: 100 },
  });
  const renderedFrame = await page.evaluate(async () => {
    const root = document.createElement("section");
    root.className = "console";
    root.style.cssText = "width:200px;height:100px;font:20px/20px monospace";
    document.body.append(root);
    const model = new BreraImageScrollTest.ConsoleModel();
    model.apply([{
      op: "image",
      source: "animated",
      buttonSource: null,
      mappingSource: null,
      height: -100,
      heightPx: true,
      width: -100,
      widthPx: true,
      y: 0,
      yPx: true,
      alt: "animated",
      value: null,
    }, { op: "newline" }]);
    const renderer = new BreraImageScrollTest.ConsoleRenderer(root);
    renderer.setImageResolver(async () => ({
      width: 100,
      height: 100,
      x: 0,
      y: 0,
      frames: [{
        url: "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='30'/>",
        width: 20,
        height: 30,
        x: 10,
        y: 20,
        delay: 1000,
      }],
    }));
    renderer.render(model.lines);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const image = root.querySelector("img");
    const result = { transform: image?.style.transform, width: image?.style.width, height: image?.style.height };
    root.remove();
    return result;
  });
  assert.deepEqual(renderedFrame, {
    transform: "translate(70px, 50px) scale(-1, -1)",
    width: "20px",
    height: "30px",
  });
  const interactiveImages = await page.evaluate(async () => {
    const normalUrl = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'/>";
    const hoverUrl = "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='30' height='10'/>";
    const root = document.createElement("section");
    root.className = "console";
    root.style.cssText = "width:240px;height:120px;font:20px/20px monospace";
    document.body.append(root);
    const model = new BreraImageScrollTest.ConsoleModel();
    model.apply([{
      op: "image",
      source: "normal",
      buttonSource: "hover",
      mappingSource: null,
      height: 20,
      heightPx: true,
      width: 20,
      widthPx: true,
      y: 0,
      yPx: true,
      alt: "hoverable",
      value: { type: "int", value: 1 },
    }, { op: "newline" }]);
    model.activateChoices(1, true);
    const renderer = new BreraImageScrollTest.ConsoleRenderer(root);
    renderer.setImageResolver(async (name) => name === "hover"
      ? { url: hoverUrl, width: 30, height: 10, x: 0, y: 0 }
      : { url: normalUrl, width: 20, height: 20, x: 0, y: 0 });
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const button = root.querySelector("button.console-choice");
    button.dispatchEvent(new PointerEvent("pointerenter", { bubbles: true }));
    await new Promise(requestAnimationFrame);
    const hovered = root.querySelector("img")?.getAttribute("src") === hoverUrl;
    button.dispatchEvent(new PointerEvent("pointerleave", { bubbles: true }));
    await new Promise(requestAnimationFrame);
    const restored = root.querySelector("img")?.getAttribute("src") === normalUrl;
    renderer.setAnimationInterval(1);
    const flipModel = new BreraImageScrollTest.ConsoleModel();
    flipModel.apply([{
      op: "image",
      source: "flip-animation",
      buttonSource: null,
      mappingSource: null,
      height: -100,
      heightPx: true,
      width: -100,
      widthPx: true,
      y: 0,
      yPx: true,
      alt: "flip animation",
      value: null,
    }, { op: "newline" }]);
    const flipRoot = document.createElement("section");
    flipRoot.className = "console";
    flipRoot.style.cssText = root.style.cssText;
    document.body.append(flipRoot);
    const flipRenderer = new BreraImageScrollTest.ConsoleRenderer(flipRoot);
    flipRenderer.setAnimationInterval(1);
    flipRenderer.setImageResolver(async () => ({
      width: 100,
      height: 100,
      x: 0,
      y: 0,
      frames: [
        { url: normalUrl, width: 20, height: 30, x: 10, y: 20, delay: 500 },
        { url: hoverUrl, width: 30, height: 10, x: 40, y: 50, delay: 1000 },
      ],
    }));
    flipRenderer.render(flipModel.lines);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const first = flipRoot.querySelector("img");
    const firstFrame = {
      transform: first?.style.transform,
      width: first?.style.width,
      height: first?.style.height,
    };
    await new Promise((resolve) => setTimeout(resolve, 600));
    const second = flipRoot.querySelector("img");
    const secondFrame = {
      transform: second?.style.transform,
      width: second?.style.width,
      height: second?.style.height,
    };
    renderer.setAnimationInterval(null);
    flipRenderer.setAnimationInterval(null);
    root.remove();
    flipRoot.remove();
    return { hovered, restored, firstFrame, secondFrame };
  });
  assert.equal(interactiveImages.hovered, true);
  assert.equal(interactiveImages.restored, true);
  assert.deepEqual(interactiveImages.firstFrame, {
    transform: "translate(70px, 50px) scale(-1, -1)",
    width: "20px",
    height: "30px",
  });
  assert.deepEqual(interactiveImages.secondFrame, {
    transform: "translate(30px, 40px) scale(-1, -1)",
    width: "30px",
    height: "10px",
  });
  await page.evaluate(() => {
    const model = new BreraImageScrollTest.ConsoleModel();
    for (let index = 0; index < 12; index += 1) {
      model.apply([{ op: "text", text: `filler ${index}` }, { op: "newline" }]);
    }
    model.apply([
      {
        op: "image",
        source: "large",
        buttonSource: null,
        mappingSource: null,
        height: 400,
        heightPx: true,
        width: 400,
        widthPx: true,
        y: 0,
        yPx: true,
        alt: "<img src='large' width='400px' height='400px'>",
        value: null,
      },
      { op: "newline" },
      { op: "text", text: "title" },
      { op: "newline" },
      { op: "button", label: "[0] continue", value: { type: "int", value: 0 } },
      { op: "newline" },
    ]);
    model.activateChoices(1, true);
    const renderer = new BreraImageScrollTest.ConsoleRenderer(document.querySelector("#console"), {
      onInput: (value, _event, mapColor) => {
        globalThis.selected = [...(globalThis.selected ?? []), value];
        globalThis.mapColor = mapColor;
        return true;
      },
    });
    globalThis.resolveImage = null;
    renderer.setImageResolver(() => new Promise((resolve) => {
      globalThis.resolveImage = resolve;
    }));
    globalThis.image = {
      url: "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==",
      width: 1,
      height: 1,
      x: 0,
      y: 0,
    };
    globalThis.imageRenderer = renderer;
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
  });
  await page.waitForFunction(() => typeof globalThis.resolveImage === "function");
  const pending = await page.locator("#console .console-image").evaluate((element) => ({
    text: element.textContent,
    width: element.getBoundingClientRect().width,
    height: element.getBoundingClientRect().height,
  }));
  assert.deepEqual(pending, { text: "", width: 400, height: 20 });
  await page.evaluate(() => globalThis.resolveImage(globalThis.image));
  await page.waitForFunction(() => Boolean(document.querySelector("#console img")));
  const result = await page.evaluate(() => {
    const consoleElement = document.querySelector("#console");
    const choice = document.querySelector("button.console-choice");
    const rect = choice?.getBoundingClientRect();
    const lines = [...document.querySelectorAll(".console-line")];
    const imageLine = lines[12];
    const titleLine = lines[13];
    const image = imageLine?.querySelector(".console-image");
    const imageRect = image?.querySelector("img")?.getBoundingClientRect();
    return {
      scrollGap: consoleElement.scrollHeight - consoleElement.scrollTop - consoleElement.clientHeight,
      choice: rect && [rect.top, rect.bottom],
      console: consoleElement.getBoundingClientRect().toJSON(),
      imageLine: imageLine?.getBoundingClientRect().toJSON(),
      imageLineOffsetHeight: imageLine?.offsetHeight,
      imageLineClientHeight: imageLine?.clientHeight,
      titleLine: titleLine?.getBoundingClientRect().toJSON(),
      image: imageRect?.toJSON(),
      imageContainer: image?.getBoundingClientRect().toJSON(),
    };
  });
  assert.ok(result.scrollGap < 4, `console was not pinned to bottom (${result.scrollGap}px)`);
  assert.ok(result.choice && result.choice[1] <= result.console.bottom + 1, "choice remained below viewport");
  assert.equal(result.imageLineOffsetHeight, 20, JSON.stringify(result));
  assert.equal(result.imageLineClientHeight, 20, JSON.stringify(result));
  assert.equal(result.imageLine.height, 20, JSON.stringify(result));
  assert.equal(result.imageContainer.height, 20, JSON.stringify(result));
  assert.equal(result.titleLine.top - result.imageContainer.top, 20, JSON.stringify(result));
  assert.ok(result.image.bottom > result.imageContainer.bottom, JSON.stringify(result));
  assert.equal(result.imageContainer.width, pending.width);
  assert.equal(result.imageContainer.height, pending.height);
  assert.equal(await page.locator("#console .console-image").textContent(), "");

  await page.evaluate(() => {
    const consoleElement = document.querySelector("#console");
    consoleElement.scrollTop = 0;
    globalThis.resolveImage = null;
    globalThis.imageRenderer.setImageResolver(() => new Promise((resolve) => {
      globalThis.resolveImage = resolve;
    }));
    globalThis.imageRenderer.invalidateImages();
  });
  await page.waitForFunction(() => typeof globalThis.resolveImage === "function");
  await page.evaluate(() => globalThis.resolveImage(globalThis.image));
  await page.waitForFunction(() => Boolean(document.querySelector("#console img")));
  assert.equal(await page.locator("#console").evaluate((element) => element.scrollTop), 0);

  const lateImageTransition = await page.evaluate(async () => {
    const root = document.createElement("section");
    root.className = "console";
    root.style.cssText = "display:flex;flex-direction:column;overflow:auto;overflow-anchor:none;width:240px;height:100px;font:20px/20px monospace";
    document.body.append(root);
    const model = new BreraImageScrollTest.ConsoleModel();
    for (let index = 0; index < 15; index += 1) {
      model.apply([{ op: "text", text: `transition ${index}` }, { op: "newline" }]);
    }
    model.apply([{
      op: "image", source: "transition", buttonSource: null, mappingSource: null,
      height: 400, heightPx: true, width: 400, widthPx: true, y: 0, yPx: true,
      alt: "transition", value: null,
    }, { op: "newline" }]);
    const image = {
      url: "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw==",
      width: 1, height: 1, x: 0, y: 0,
    };
    let finish;
    const renderer = new BreraImageScrollTest.ConsoleRenderer(root);
    renderer.setImageResolver(() => new Promise((resolve) => { finish = resolve; }));
    renderer.render(model.lines);
    await new Promise(requestAnimationFrame);
    finish?.(image);
    await new Promise((resolve) => setTimeout(resolve, 0));
    await new Promise(requestAnimationFrame);
    root.scrollTop = 0;
    renderer.setImageResolver(() => new Promise((resolve) => { finish = resolve; }));
    renderer.invalidateImages();
    await new Promise(requestAnimationFrame);
    root.scrollTop = root.scrollHeight;
    const before = {
      top: root.scrollTop,
      height: root.scrollHeight,
      gap: root.scrollHeight - root.scrollTop - root.clientHeight,
    };
    finish?.(image);
    await new Promise((resolve) => setTimeout(resolve, 0));
    await new Promise(requestAnimationFrame);
    const after = {
      top: root.scrollTop,
      height: root.scrollHeight,
      gap: root.scrollHeight - root.scrollTop - root.clientHeight,
    };
    root.remove();
    return { before, after };
  });
  assert.ok(lateImageTransition.before.gap <= 4, JSON.stringify(lateImageTransition));
  assert.ok(lateImageTransition.after.height > lateImageTransition.before.height, JSON.stringify(lateImageTransition));
  assert.ok(lateImageTransition.after.gap <= 4, JSON.stringify(lateImageTransition));

  const retained = await page.evaluate(() => {
    const consoleElement = document.querySelector("#console");
    consoleElement.scrollTop = consoleElement.scrollHeight;
    globalThis.resolveImage = null;
    globalThis.imageRenderer.setImageResolver(() => new Promise((resolve) => {
      globalThis.resolveImage = resolve;
    }));
    globalThis.imageRenderer.invalidateImages();
    return {
      scrollHeight: consoleElement.scrollHeight,
      clientHeight: consoleElement.clientHeight,
    };
  });
  assert.ok(retained.scrollHeight > retained.clientHeight);
  await page.locator("#console").evaluate((element) => {
    element.scrollTop = 0;
  });
  await page.waitForFunction(() => typeof globalThis.resolveImage === "function");
  await page.evaluate(() => globalThis.resolveImage(globalThis.image));
  await page.waitForFunction(() => Boolean(document.querySelector("#console img")));
  assert.equal(await page.locator("#console").evaluate((element) => element.scrollTop), 0);

  const resizedScroll = await page.evaluate(async () => {
    const root = document.createElement("section");
    root.className = "console";
    root.style.cssText = "display:flex;flex-direction:column;overflow:auto;width:240px;height:100px;font:20px/20px monospace";
    document.body.append(root);
    const model = new BreraImageScrollTest.ConsoleModel();
    for (let index = 0; index < 30; index += 1) {
      model.apply([{ op: "text", text: `resize ${index} ${"x".repeat(80)}` }, { op: "newline" }]);
    }
    const renderer = new BreraImageScrollTest.ConsoleRenderer(root);
    renderer.render(model.lines);
    await new Promise(requestAnimationFrame);
    root.style.height = "60px";
    root.style.width = "120px";
    renderer.render(model.lines);
    const pinned = root.scrollHeight - root.scrollTop - root.clientHeight;
    root.scrollTop = 0;
    root.style.height = "80px";
    root.style.width = "240px";
    renderer.render(model.lines);
    const readerPosition = root.scrollTop;
    root.scrollTop = root.scrollHeight;
    await new Promise(requestAnimationFrame);
    root.style.height = "50px";
    root.dispatchEvent(new Event("scroll"));
    renderer.render(model.lines);
    const repinned = root.scrollHeight - root.scrollTop - root.clientHeight;
    root.scrollTop = 0;
    renderer.render(model.lines);
    root.scrollTop = root.scrollHeight;
    root.style.height = "40px";
    renderer.render(model.lines);
    const immediate = root.scrollHeight - root.scrollTop - root.clientHeight;
    root.remove();
    return { pinned, readerPosition, repinned, immediate };
  });
  assert.ok(resizedScroll.pinned <= 4, JSON.stringify(resizedScroll));
  assert.equal(resizedScroll.readerPosition, 0, JSON.stringify(resizedScroll));
  assert.ok(resizedScroll.repinned <= 4, JSON.stringify(resizedScroll));
  assert.ok(resizedScroll.immediate <= 4, JSON.stringify(resizedScroll));

  await page.evaluate(() => {
    const model = new BreraImageScrollTest.ConsoleModel();
    model.apply([{
      op: "image",
      source: "choice-image",
      buttonSource: null,
      mappingSource: null,
      height: 100,
      heightPx: true,
      width: 200,
      widthPx: true,
      y: -60,
      yPx: true,
      alt: "choice image",
      value: { type: "int", value: 7 },
    }, { op: "newline" }]);
    model.activateChoices(7, true);
    globalThis.resolveImage = null;
    globalThis.imageRenderer.setImageResolver(() => new Promise((resolve) => {
      globalThis.resolveImage = resolve;
    }));
    globalThis.imageRenderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
  });
  await page.waitForFunction(() => typeof globalThis.resolveImage === "function");
  await page.evaluate(() => globalThis.resolveImage(globalThis.image));
  await page.waitForFunction(() => Boolean(document.querySelector("#console img")));
  const hit = await page.evaluate(() => {
    const button = document.querySelector("button.console-choice");
    const image = document.querySelector(".console-image img");
    if (!button || !image) return null;
    const buttonRect = button.getBoundingClientRect();
    const imageRect = image.getBoundingClientRect();
    const x = imageRect.left + 10;
    const y = imageRect.bottom - 10;
    const target = document.elementFromPoint(x, y);
    target?.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: x, clientY: y }));
    return {
      outsideButton: y < buttonRect.top || y > buttonRect.bottom,
      target: target?.tagName,
      selected: globalThis.selected,
      button: buttonRect.toJSON(),
      image: imageRect.toJSON(),
    };
  });
  assert.ok(hit?.outsideButton, JSON.stringify(hit));
  assert.equal(hit?.target, "IMG", JSON.stringify(hit));
  assert.deepEqual(hit?.selected, ["7"], JSON.stringify(hit));

  const mapped = await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = 2;
    canvas.height = 2;
    const context = canvas.getContext("2d");
    if (!context) return null;
    context.fillStyle = "#112233";
    context.fillRect(0, 0, 2, 1);
    context.fillStyle = "#AABBCC";
    context.fillRect(0, 1, 2, 1);
    const mapUrl = canvas.toDataURL();
    const model = new BreraImageScrollTest.ConsoleModel();
    model.apply([{
      op: "image",
      source: "mapped-image",
      buttonSource: null,
      mappingSource: "mapped-map",
      height: 180,
      heightPx: true,
      width: 180,
      widthPx: true,
      y: 0,
      yPx: true,
      alt: "mapped image",
      value: { type: "int", value: 8 },
    }, { op: "newline" }]);
    model.activateChoices(8, true);
    globalThis.resolveImage = null;
    globalThis.imageRenderer.setImageResolver((name) => new Promise((resolve) => {
      if (name === "mapped-map") resolve({ url: mapUrl, width: 2, height: 2, x: 0, y: 0 });
      else resolve({ url: mapUrl, width: 2, height: 2, x: 0, y: 0 });
    }));
    globalThis.imageRenderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    return mapUrl;
  });
  assert.ok(mapped);
  await page.waitForFunction(() => document.querySelector(".console-image img")?.style.visibility === "visible");
  const mapColor = await page.evaluate(async () => {
    const image = document.querySelector(".console-image img");
    if (!image || !globalThis.mapColor) return null;
    const rect = image.getBoundingClientRect();
    image.dispatchEvent(new MouseEvent("click", {
      bubbles: true,
      clientX: rect.left + rect.width / 2,
      clientY: rect.bottom - 1,
    }));
    return await globalThis.mapColor;
  });
  assert.equal(mapColor, 0xAABBCC);

  const croppedMapColor = await page.evaluate(async () => {
    const canvas = document.createElement("canvas");
    canvas.width = 2;
    canvas.height = 2;
    const context = canvas.getContext("2d");
    if (!context) return null;
    context.fillStyle = "#112233";
    context.fillRect(0, 0, 1, 2);
    context.fillStyle = "#AABBCC";
    context.fillRect(1, 0, 1, 2);
    const mapUrl = canvas.toDataURL();
    const root = document.createElement("section");
    root.className = "console";
    root.style.cssText = "width:200px;height:100px;font:16px/20px monospace";
    document.body.append(root);
    const model = new BreraImageScrollTest.ConsoleModel();
    model.apply([{
      op: "image",
      source: "cropped-image",
      buttonSource: null,
      mappingSource: "cropped-map",
      height: 40,
      heightPx: true,
      width: 40,
      widthPx: true,
      y: 0,
      yPx: true,
      alt: "cropped image",
      value: { type: "int", value: 9 },
    }, { op: "newline" }]);
    model.activateChoices(9, true);
    const renderer = new BreraImageScrollTest.ConsoleRenderer(root, {
      onInput: (_value, _event, mapColor) => {
        globalThis.croppedMapColor = mapColor;
        return true;
      },
    });
    renderer.setImageResolver(async (name) => name === "cropped-map"
      ? { url: mapUrl, width: 2, height: 2, x: 0, y: 0 }
      : {
        width: 2,
        height: 2,
        x: 0,
        y: 0,
        frames: [{
          url: "data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' width='1' height='2'/>",
          width: 1,
          height: 2,
          x: 1,
          y: 0,
          delay: 1000,
        }],
      });
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const image = root.querySelector(".console-image img");
    if (!image) return null;
    const rect = image.getBoundingClientRect();
    image.dispatchEvent(new MouseEvent("click", {
      bubbles: true,
      clientX: rect.left + 2,
      clientY: rect.top + rect.height - 1,
    }));
    const color = await globalThis.croppedMapColor;
    root.remove();
    return { color, rect: rect.toJSON() };
  });
  assert.equal(croppedMapColor?.color, 0xAABBCC, JSON.stringify(croppedMapColor));

  const signedMapColors = await page.evaluate(async () => {
    const canvasUrl = (width, height, colors) => {
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      const context = canvas.getContext("2d");
      if (!context) throw new Error("2D context unavailable");
      for (const [index, color] of colors.entries()) {
        context.fillStyle = color;
        context.fillRect(width === 1 ? 0 : index, height === 1 ? 0 : index, 1, 1);
      }
      return canvas.toDataURL();
    };
    const cases = [
      {
        width: -100,
        height: 40,
        source: { width: 2, height: 1 },
        sourceUrl: canvasUrl(2, 1, ["#ff0000", "#0000ff"]),
        mapUrl: canvasUrl(2, 1, ["#ff0000", "#0000ff"]),
        click: (rect) => [rect.right - 1, rect.top + rect.height / 2],
      },
      {
        width: 40,
        height: -100,
        source: { width: 1, height: 2 },
        sourceUrl: canvasUrl(1, 2, ["#00ff00", "#ffff00"]),
        mapUrl: canvasUrl(1, 2, ["#00ff00", "#ffff00"]),
        click: (rect) => [rect.left + rect.width / 2, rect.bottom - 1],
      },
      {
        width: -100,
        height: 40,
        source: { width: 2, height: 1 },
        sourceUrl: canvasUrl(2, 1, ["#ff0000", "#0000ff"]),
        mapUrl: canvasUrl(2, 1, ["#ff0000", "#0000ff"]),
        click: (rect) => [rect.left + rect.width / 2, rect.top + rect.height / 2],
      },
      {
        width: 40,
        height: -100,
        source: { width: 1, height: 2 },
        sourceUrl: canvasUrl(1, 2, ["#00ff00", "#ffff00"]),
        mapUrl: canvasUrl(1, 2, ["#00ff00", "#ffff00"]),
        click: (rect) => [rect.left + rect.width / 2, rect.top + rect.height / 2],
      },
      {
        width: -100,
        height: 40,
        source: { width: 2, height: 1 },
        sourceUrl: canvasUrl(2, 1, ["#ff0000", "#0000ff"]),
        mapUrl: canvasUrl(2, 1, ["#ff0000", "#0000ff"]),
        click: (rect) => [rect.left, rect.top + rect.height / 2],
      },
      {
        width: 40,
        height: -100,
        source: { width: 1, height: 2 },
        sourceUrl: canvasUrl(1, 2, ["#00ff00", "#ffff00"]),
        mapUrl: canvasUrl(1, 2, ["#00ff00", "#ffff00"]),
        click: (rect) => [rect.left + rect.width / 2, rect.top],
      },
    ];
    const colors = [];
    for (const test of cases) {
      const root = document.createElement("section");
      root.className = "console";
      root.style.cssText = "width:200px;height:120px;font:16px/20px monospace";
      document.body.append(root);
      const model = new BreraImageScrollTest.ConsoleModel();
      model.apply([{
        op: "image",
        source: "signed-source",
        buttonSource: null,
        mappingSource: "signed-map",
        height: test.height,
        heightPx: true,
        width: test.width,
        widthPx: true,
        y: 0,
        yPx: true,
        alt: "signed mapped image",
        value: { type: "int", value: 1 },
      }, { op: "newline" }]);
      model.activateChoices(1, true);
      let mapColor;
      const renderer = new BreraImageScrollTest.ConsoleRenderer(root, {
        onInput: (_value, _event, color) => {
          mapColor = color;
          return true;
        },
      });
      renderer.setImageResolver(async (name) => name === "signed-map"
        ? { url: test.mapUrl, ...test.source, x: 0, y: 0 }
        : { url: test.sourceUrl, ...test.source, x: 0, y: 0 });
      renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
      await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
      const image = root.querySelector(".console-image img");
      if (!image) throw new Error("signed mapped image was not mounted");
      const rect = image.getBoundingClientRect();
      const [clientX, clientY] = test.click(rect);
      image.dispatchEvent(new MouseEvent("click", {
        bubbles: true,
        clientX,
        clientY,
      }));
      colors.push(await mapColor);
      root.remove();
    }
    return colors;
  });
  assert.deepEqual(signedMapColors, [0xff0000, 0x00ff00, 0xff0000, 0x00ff00, 0x0000ff, 0xffff00]);

  const mapRetry = await page.evaluate(async () => {
    const results = [];
    for (const reject of [false, true]) {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 1;
      const root = document.createElement("section");
      root.className = "console";
      document.body.append(root);
      const model = new BreraImageScrollTest.ConsoleModel();
      model.apply([{
        op: "image", source: "source", mappingSource: "map", buttonSource: null,
        width: 40, widthPx: true, height: 40, heightPx: true, y: 0, yPx: true,
        alt: "map", value: { type: "int", value: 1 },
      }, { op: "newline" }]);
      model.activateChoices(1, true);
      let attempts = 0;
      let color;
      const renderer = new BreraImageScrollTest.ConsoleRenderer(root, {
        onInput: (_value, _event, value) => { color = value; return true; },
      });
      renderer.setImageResolver(async (name) => {
        if (name === "source") return { url: canvas.toDataURL(), width: 1, height: 1, x: 0, y: 0 };
        if (++attempts === 1) {
          if (reject) throw new Error("temporary map failure");
          return null;
        }
        return { width: 1, height: 1, x: 0, y: 0, sampleColor: async () => 0xaabbcc };
      });
      renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
      for (let index = 0; index < 30 && attempts === 0; index += 1) await new Promise(requestAnimationFrame);
      await new Promise(requestAnimationFrame);
      const image = root.querySelector("img");
      const bounds = image.getBoundingClientRect();
      const click = async () => {
        image.dispatchEvent(new MouseEvent("click", { bubbles: true, clientX: bounds.left + 10, clientY: bounds.top + 10 }));
        return color;
      };
      const first = await click();
      const second = await click();
      root.remove();
      results.push({ first, second, attempts });
    }
    return results;
  });
  assert.deepEqual(mapRetry, [
    { first: 0xaabbcc, second: 0xaabbcc, attempts: 2 },
    { first: 0xaabbcc, second: 0xaabbcc, attempts: 2 },
  ]);

  const animationClock = await page.evaluate(async () => {
    const originalPerformance = globalThis.performance;
    const originalSet = window.setTimeout;
    const originalClear = window.clearTimeout;
    let now = 0;
    let nextId = 1;
    const timers = new Map();
    Object.defineProperty(globalThis, "performance", { configurable: true, value: { now: () => now } });
    window.setTimeout = (callback, delay) => {
      const id = nextId++;
      timers.set(id, { at: now + delay, callback });
      return id;
    };
    window.clearTimeout = (id) => timers.delete(id);
    const root = document.createElement("section");
    root.className = "console";
    document.body.append(root);
    try {
      const urls = ["data:image/png;base64,AA==", "data:image/png;base64,AQ=="];
      const source = {
        width: 1, height: 1, x: 0, y: 0,
        frames: urls.map((url) => ({ url, width: 1, height: 1, x: 0, y: 0, delay: 100 })),
        animationState: () => ({ index: Math.floor(now / 100) % 2, remaining: 100 - now % 100 }),
      };
      const renderer = new BreraImageScrollTest.ConsoleRenderer(root);
      renderer.setAnimationInterval(60);
      renderer.setImageResolver(async () => source);
      const line = (id) => ({
        id, text: "", alignment: "LEFT", noBreak: false, single: true, transient: false,
        segments: [{ text: "", image: { source: "animated", width: 20, widthPx: true, height: 20, heightPx: true, y: 0, yPx: true } }],
      });
      const first = line(1);
      renderer.render([first]);
      for (let index = 0; index < 20 && timers.size === 0; index += 1) await Promise.resolve();
      const initialDelay = [...timers.values()][0].at;
      const advance = (target) => {
        while (true) {
          const next = [...timers].sort((left, right) => left[1].at - right[1].at)[0];
          if (!next || next[1].at > target) break;
          timers.delete(next[0]);
          now = next[1].at;
          next[1].callback();
        }
        now = target;
      };
      advance(180);
      renderer.render([first, line(2)]);
      for (let index = 0; index < 20 && root.querySelectorAll("img").length < 2; index += 1) await Promise.resolve();
      const at180 = [...root.querySelectorAll("img")].map((image) => urls.indexOf(image.getAttribute("src")));
      advance(240);
      const at240 = [...root.querySelectorAll("img")].map((image) => urls.indexOf(image.getAttribute("src")));
      advance(300);
      const at300 = [...root.querySelectorAll("img")].map((image) => urls.indexOf(image.getAttribute("src")));
      renderer.setAnimationInterval(null);
      return { initialDelay, at180, at240, at300 };
    } finally {
      root.remove();
      window.setTimeout = originalSet;
      window.clearTimeout = originalClear;
      Object.defineProperty(globalThis, "performance", { configurable: true, value: originalPerformance });
    }
  });
  assert.deepEqual(animationClock, { initialDelay: 120, at180: [1, 1], at240: [0, 0], at300: [1, 1] });

  await page.evaluate(() => {
    const model = new BreraImageScrollTest.ConsoleModel();
    model.apply([{
      op: "image",
      source: "animated",
      buttonSource: null,
      mappingSource: null,
      height: 20,
      heightPx: true,
      width: 20,
      widthPx: true,
      y: 0,
      yPx: true,
      alt: "animated image",
      value: null,
    }, { op: "newline" }]);
    globalThis.resolveImage = null;
    globalThis.imageRenderer.setAnimationInterval(1);
    globalThis.imageRenderer.setImageResolver(() => new Promise((resolve) => {
      globalThis.resolveImage = resolve;
    }));
    globalThis.imageRenderer.render(model.lines);
  });
  await page.waitForFunction(() => typeof globalThis.resolveImage === "function");
  await page.evaluate(() => globalThis.resolveImage({
    frames: [
      { url: globalThis.image.url, width: 1, height: 1, x: 0, y: 0, delay: 20 },
      { url: "", width: 0, height: 0, x: 0, y: 0, delay: 1000 },
    ],
    width: 1,
    height: 1,
  }));
  await page.waitForFunction(() => document.querySelector(".console-image img")?.style.visibility === "visible");
  await new Promise((resolve) => setTimeout(resolve, 60));
  assert.equal(await page.locator(".console-image img").evaluate((element) => element.style.visibility), "hidden");

  const fallbacks = await page.evaluate(async () => {
    const results = [];
    for (const reject of [false, true]) {
      const model = new BreraImageScrollTest.ConsoleModel();
      const alt = "<img src='missing' width='180px' height='180px'>";
      model.apply([{
        op: "image", source: "missing", height: 180, heightPx: true,
        width: 180, widthPx: true, y: 0, yPx: true, alt, value: null,
      }, { op: "newline" }]);
      globalThis.imageRenderer.setImageResolver(async () => {
        if (reject) throw new Error("image unavailable");
        return null;
      });
      globalThis.imageRenderer.render(model.lines);
      await new Promise(requestAnimationFrame);
      const image = document.querySelector("#console .console-image");
      results.push({ text: image.textContent, width: image.style.width, height: image.style.height });
    }
    return results;
  });
  for (const fallback of fallbacks) {
    assert.deepEqual(fallback, {
      text: "<img src='missing' width='180px' height='180px'>", width: "", height: "20px",
    });
  }
} finally {
  await browser.close();
}

console.log("console image scroll browser ok");
