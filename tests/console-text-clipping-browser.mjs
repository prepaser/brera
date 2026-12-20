import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-text-clipping.js";
await build({
  stdin: { contents: 'export {ConsoleModel,ConsoleRenderer} from "./web/runtime/console-model.ts";', resolveDir: process.cwd() },
  bundle: true, format: "iife", globalName: "TextTest", outfile: bundle,
});
const css = (await readFile("runtime/style.css", "utf8")).replace(/@font-face\s*\{[^}]*\}/gu, "");
const font = await readFile("runtime/fonts/brera-era-mono.woff2", "base64");
const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 360, height: 200 } });
  await page.setContent(`<style>${css}
    @font-face {font-family:"Brera Era Mono";src:url(data:font/woff2;base64,${font}) format("woff2")}
    body {margin:0;padding:20px;background:#000;--emuera-foreground:#fff}
    #console {--emuera-window-width:280px;--emuera-window-height:150px;--emuera-font-size:18px;--emuera-line-height:18px;--emuera-font-family:"Brera Era Mono";height:150px;min-height:0}
  </style><section id="console" class="console emuera-sized"></section>`);
  await page.addScriptTag({ path: bundle });
  const metrics = await page.evaluate(async () => {
    await document.fonts.load('18px "Brera Era Mono"');
    const lines = [false, true, false].map((single, id) => ({
      id, alignment: "LEFT", text: "한글 gy (2000/2000)", single, noBreak: id === 2, transient: false,
      segments: [{ text: "한글 gy (2000/2000)" }],
    }));
    lines.push({ id: 3, alignment: "LEFT", text: "background", single: false, noBreak: false, transient: false, segments: [{ text: "background", color: 0xf0a020, background: 0x123456 }] });
    new TextTest.ConsoleRenderer(document.querySelector("#console")).render(lines, null, false);
    return [...document.querySelectorAll(".line")].map(row => {
      const rect = row.getBoundingClientRect();
      const span = row.firstElementChild;
      const textRect = span.getBoundingClientRect();
      const style = getComputedStyle(row);
      return { y:rect.y, height:rect.height, textHeight:textRect.height, top:textRect.top-rect.top, overflowX:style.overflowX, overflowY:style.overflowY, background:getComputedStyle(span).backgroundColor };
    });
  });
  assert.equal(metrics.length, 4);
  for (let i = 0; i < 3; i++) {
    assert.equal(metrics[i].height, 18);
    assert.equal(metrics[i + 1].y - metrics[i].y, 18, "row spacing changed");
    assert.equal(metrics[i].background, "rgba(0, 0, 0, 0)");
    assert.ok(metrics[i].textHeight > 18 && metrics[i].top < 0, "fixture must exercise oversized font boxes");
  }
  for (const i of [1, 2]) {
    assert.equal(metrics[i].overflowX, "clip");
    assert.equal(metrics[i].overflowY, "visible");
  }
  assert.equal(metrics[3].background, "rgb(18, 52, 86)", "explicit background was lost");
  const fixed = await page.screenshot();
  const selectedRow = await page.evaluate(async () => {
    const row = document.querySelectorAll("#console > .line")[1];
    const range = document.createRange();
    range.selectNodeContents(row);
    getSelection().removeAllRanges();
    getSelection().addRange(range);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const rect = row.getBoundingClientRect();
    return {
      top: rect.top, bottom: rect.bottom, text: getSelection().toString(),
    };
  });
  assert.equal(selectedRow.text, "한글 gy (2000/2000)");
  await page.waitForFunction(() => document.querySelectorAll(".console-selection-row").length === 1);
  assert.match(await page.locator(".console-selection-row").evaluate(row => row.style.getPropertyValue("--console-selection-sizes")), / 18px$/u);
  const singleSelection = await page.screenshot();
  const selectionBounds = await page.evaluate(async ({ before, after, top, bottom }) => {
    const pixels = async data => {
      const image = new Image();
      image.src = `data:image/png;base64,${data}`;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.width;
      canvas.height = image.height;
      const ctx = canvas.getContext("2d");
      ctx.drawImage(image, 0, 0);
      return { width: image.width, data: ctx.getImageData(0, 0, image.width, image.height).data };
    };
    const original = await pixels(before);
    const selected = await pixels(after);
    let inside = 0;
    let outside = 0;
    for (let i = 0; i < original.data.length; i += 4) {
      if (original.data[i] === selected.data[i] && original.data[i + 1] === selected.data[i + 1] && original.data[i + 2] === selected.data[i + 2]) continue;
      const y = Math.floor(i / 4 / original.width);
      if (y >= Math.floor(top) && y < Math.ceil(bottom)) inside += 1;
      else outside += 1;
    }
    return { inside, outside };
  }, { before: fixed.toString("base64"), after: singleSelection.toString("base64"), ...selectedRow });
  assert.ok(selectionBounds.inside > 100, "selection background is missing");
  assert.equal(selectionBounds.outside, 0, "selection background extends into adjacent rows");
  await page.evaluate(async () => {
    getSelection().removeAllRanges();
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  });
  assert.ok(fixed.equals(await page.screenshot()), "clearing selection must restore the exact unselected pixels");
  const clipped = await page.addStyleTag({ content: ".line.single-line,.line.no-break {overflow:hidden}" });
  assert.equal(fixed.equals(await page.screenshot()), false, "vertical clipping should remove visible glyph pixels");
  await clipped.evaluate(node => node.remove());
  assert.ok(fixed.equals(await page.screenshot()), "removing diagnostic clipping must restore the same pixels");
  await page.screenshot({ path: "build/console-text-clipping.png" });
  const drag = await page.evaluate(() => {
    const rows = document.querySelectorAll("#console > .line");
    const first = rows[0].getBoundingClientRect();
    const last = rows[2].firstElementChild.getBoundingClientRect();
    return { x1: first.left, y1: first.top + 9, x2: last.right, y2: rows[2].getBoundingClientRect().top + 9 };
  });
  await page.mouse.move(drag.x1, drag.y1);
  await page.mouse.down();
  await page.mouse.move(drag.x2, drag.y2, { steps: 12 });
  await page.mouse.up();
  const selection = await page.evaluate(() => ({ text: getSelection()?.toString(),
    heights: [...document.querySelectorAll("#console > .line")].map(row => row.getBoundingClientRect().height) }));
  assert.ok(selection.text?.includes("한글 gy (2000/2000)"), "drag did not select console text");
  assert.deepEqual(selection.heights, metrics.map(row => row.height), "selection changed row spacing");
  const selected = await page.screenshot({ path: "build/console-text-selection.png" });
  const pixels = await page.evaluate(async ({ before, after }) => {
    const decode = async data => {
      const image = new Image();
      image.src = `data:image/png;base64,${data}`;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = image.width;
      canvas.height = image.height;
      const context = canvas.getContext("2d");
      context.drawImage(image, 0, 0);
      return context.getImageData(0, 0, canvas.width, canvas.height).data;
    };
    const original = await decode(before);
    const highlighted = await decode(after);
    let glyphs = 0;
    let obscured = 0;
    let background = 0;
    for (let i = 0; i < original.length; i += 4) {
      if (Math.min(original[i], original[i + 1], original[i + 2]) > 220) {
        glyphs += 1;
        if (Math.max(highlighted[i], highlighted[i + 1], highlighted[i + 2]) < 160) obscured += 1;
      }
      if (Math.max(original[i], original[i + 1], original[i + 2]) < 10 &&
        Math.max(highlighted[i], highlighted[i + 1], highlighted[i + 2]) > 20) background += 1;
    }
    return { glyphs, obscured, background };
  }, { before: fixed.toString("base64"), after: selected.toString("base64") });
  assert.ok(pixels.glyphs > 100, JSON.stringify(pixels));
  assert.equal(pixels.obscured, 0, `selection obscured bright glyph pixels: ${JSON.stringify(pixels)}`);
  assert.ok(pixels.background > 100, "selection highlight is not visible");
  await page.evaluate(() => getSelection()?.removeAllRanges());
  assert.ok(fixed.equals(await page.screenshot()), "clearing selection changed the unselected output");
  const colors = await page.evaluate(async () => {
    const island = document.createElement("section");
    island.className = "console-island";
    const span = document.createElement("span");
    span.style.color = "rgb(240, 160, 32)";
    span.textContent = "colored text";
    island.append(span);
    document.body.append(island);
    const output = document.querySelector("#console .line:last-child > span");
    await new Promise(requestAnimationFrame);
    const result = [output, span].map(element => ({
      color: getComputedStyle(element, "::selection").color,
      background: getComputedStyle(element, "::selection").backgroundColor,
      managed: Boolean(element.closest(".console-selection-managed")),
    }));
    island.remove();
    return result;
  });
  for (const color of colors) {
    assert.equal(color.color, "rgb(240, 160, 32)", JSON.stringify(colors));
    assert.equal(color.background, color.managed ? "rgba(0, 0, 0, 0)" : "rgba(202, 201, 196, 0.28)");
  }
  const scrolling = await page.evaluate(() => {
    const element = document.querySelector("#console");
    const renderer = new TextTest.ConsoleRenderer(element);
    const lines = [];
    let maxBottomGap = 0;
    for (let id = 0; id < 50; id++) {
      lines.push({ id, alignment: "LEFT", text: "한글 gy", single: id % 2 === 0, noBreak: id % 2 === 1, transient: false, segments: [{ text: "한글 gy" }] });
      renderer.render(lines, null, false);
      maxBottomGap = Math.max(maxBottomGap, element.scrollHeight - element.scrollTop - element.clientHeight);
    }
    element.scrollTop = element.scrollHeight - element.clientHeight - 4;
    lines.push({ ...lines[0], id: 50 });
    renderer.render(lines, null, false);
    const boundaryGap = element.scrollHeight - element.scrollTop - element.clientHeight;
    element.scrollTop = 0;
    lines.push({ ...lines[0], id: 51 });
    renderer.render(lines, null, false);
    return { maxBottomGap, boundaryGap, preservedScrollback:element.scrollTop };
  });
  assert.ok(scrolling.maxBottomGap < 4, JSON.stringify(scrolling));
  assert.ok(scrolling.boundaryGap < 1, JSON.stringify(scrolling));
  assert.equal(scrolling.preservedScrollback, 0, "new output moved a reader away from scrollback");
  const wrapped = await page.evaluate(async () => {
    const element = document.querySelector("#console");
    element.style.width = "180px";
    element.style.height = "110px";
    const text = "01234 ".repeat(15);
    new TextTest.ConsoleRenderer(element).render([
      { id: 100, alignment: "LEFT", text, single: false, noBreak: false, transient: false, segments: [{ text }] },
    ]);
    const row = element.querySelector(".line");
    const node = row.querySelector("span").firstChild;
    getSelection().setBaseAndExtent(node, 83, node, 3);
    return { text: getSelection().toString(), expected: text.slice(3, 83) };
  });
  await page.waitForFunction(() => {
    const row = document.querySelector("#console .line");
    return row?.classList.contains("console-selection-row") &&
      row.style.getPropertyValue("--console-selection-positions").split(",").length > 1;
  }, undefined, { timeout: 2000 });
  const wrappedPaint = await page.locator("#console .line").evaluate((row) => ({
    positions: row.style.getPropertyValue("--console-selection-positions").split(","),
    sizes: row.style.getPropertyValue("--console-selection-sizes").split(","),
  }));
  Object.assign(wrapped, wrappedPaint);
  assert.equal(wrapped.text, wrapped.expected, "reverse selection changed copied text");
  assert.ok(wrapped.positions.length > 1, "wrapped selection was not split into line bands");
  for (const position of wrapped.positions) assert.equal(Number.parseFloat(position.split(" ")[1]) % 18, 0);
  for (const size of wrapped.sizes) assert.equal(Number.parseFloat(size.split(" ")[1]), 18);
  await page.evaluate(() => { document.querySelector("#console").style.width = "126px"; });
  await page.waitForFunction(count =>
    document.querySelector("#console .line").style.getPropertyValue("--console-selection-positions").split(",").length > count,
  wrapped.positions.length);
  assert.equal(await page.evaluate(() => getSelection().toString()), wrapped.expected);
  const selectedScrollHeight = await page.locator("#console").evaluate(element => element.scrollHeight);
  await page.locator("#console").evaluate(element => { element.scrollTop = element.scrollHeight; });
  await page.evaluate(async () => {
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  });
  assert.equal(await page.locator("#console").evaluate(element => element.scrollHeight), selectedScrollHeight);
  assert.equal(await page.evaluate(() => getSelection().toString()), wrapped.expected);
  await page.evaluate(async () => {
    const outside = document.createElement("p");
    outside.textContent = "outside console";
    document.body.append(outside);
    const range = document.createRange();
    range.selectNodeContents(outside);
    getSelection().removeAllRanges();
    getSelection().addRange(range);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
  });
  assert.equal(await page.locator(".console-selection-row").count(), 0, "old highlight survived selection outside the console");
  const fixedDivisionSelection = await page.evaluate(async () => {
    const root = document.createElement("section");
    root.className = "console";
    root.style.cssText = "position:absolute;left:20px;top:100px;width:240px;height:80px;padding:0;overflow:auto";
    document.body.append(root);
    const model = new TextTest.ConsoleModel();
    model.apply([{
      op: "division",
      x: 0, xPx: true, y: 100, yPx: true, width: 180, widthPx: true,
      height: 40, heightPx: true, depth: 0, color: null, relative: false,
      margin: [], marginPx: [], padding: [], paddingPx: [], border: [], borderPx: [],
      radius: [], radiusPx: [], borderColors: [], head: "<div display='absolute'>",
      ops: [{ op: "text", text: "outside fixed" }],
    }, { op: "newline" }]);
    const renderer = new TextTest.ConsoleRenderer(root);
    renderer.render(model.lines);
    await new Promise(resolve => queueMicrotask(resolve));
    const row = root.querySelector(".console-division .console-line");
    if (!row) throw new Error("fixed division row was not rendered");
    const range = document.createRange();
    range.selectNodeContents(row);
    getSelection().removeAllRanges();
    getSelection().addRange(range);
    await new Promise(requestAnimationFrame);
    await new Promise(requestAnimationFrame);
    const bounds = row.getBoundingClientRect();
    const rootBounds = root.getBoundingClientRect();
    const result = {
      outsideRoot: bounds.top < rootBounds.top || bounds.bottom > rootBounds.bottom,
      painted: row.classList.contains("console-selection-row"),
      sizes: row.style.getPropertyValue("--console-selection-sizes"),
    };
    root.remove();
    return result;
  });
  assert.equal(fixedDivisionSelection.outsideRoot, true);
  assert.equal(fixedDivisionSelection.painted, true, JSON.stringify(fixedDivisionSelection));
  assert.notEqual(fixedDivisionSelection.sizes, "", JSON.stringify(fixedDivisionSelection));
} finally {
  await browser.close();
}
console.log("console text clipping ok");
