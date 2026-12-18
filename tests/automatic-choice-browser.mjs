import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { build } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/automatic-choice-browser.js";
await build({
  stdin: {
    contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts";',
    resolveDir: process.cwd(),
    sourcefile: "automatic-choice-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraAutomaticChoiceTest",
  platform: "browser",
  outfile: bundle,
});

const css = await readFile("runtime/style.css", "utf8");
const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 420, height: 260 } });
  await page.setContent(`<style>${css}</style><section id="console" class="console emuera-sized" style="--emuera-font-size:18px;--emuera-line-height:22px;width:380px;height:180px;min-height:0;max-height:none"></section>`);
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(() => {
    const root = document.querySelector("#console");
    const selected = [];
    globalThis.__automaticSelected = selected;
    const model = new BreraAutomaticChoiceTest.ConsoleModel();
    model.apply([
      { op: "text", text: "[9]old" },
      { op: "newline" },
    ]);
    model.activateChoices(1, true);
    model.apply([
      { op: "text", text: "[1]Test " },
      { op: "color", rgb: 0xff0000 },
      { op: "text", text: "Status" },
      { op: "color", rgb: null },
      { op: "text", text: " " },
      { op: "text", text: "(2000/2000)" },
      { op: "newline" },
      { op: "text", text: "[1]A" },
      { op: "text", text: "  " },
      { op: "text", text: "[2]B" },
      { op: "newline" },
      { op: "text", text: "[1]C" },
      { op: "text", text: "  " },
      { op: "text", text: "[1]D" },
      { op: "newline" },
      { op: "text", text: "[1]long " + "ＡＢ ".repeat(30) },
      { op: "newline" },
    ]);
    model.activateChoices(2, true);
    const renderer = new BreraAutomaticChoiceTest.ConsoleRenderer(root, {
      onInput: (value) => {
        selected.push(value);
        return true;
      },
    });
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    const lines = [...root.querySelectorAll(".console-line")];
    const describe = (line) => [...line.querySelectorAll(":scope > button.console-choice")].map((button) => ({
      text: button.textContent,
      disabled: button.disabled,
      height: button.getBoundingClientRect().height,
    }));
    const first = describe(lines[1]);
    const separate = describe(lines[2]);
    const duplicate = describe(lines[3]);
    const long = describe(lines[4]);
    const snapshotRoot = document.createElement("section");
    snapshotRoot.style.display = "none";
    document.body.append(snapshotRoot);
    const restored = new BreraAutomaticChoiceTest.ConsoleModel();
    restored.restore(model.snapshot());
    const snapshotRenderer = new BreraAutomaticChoiceTest.ConsoleRenderer(snapshotRoot);
    snapshotRenderer.render(restored.lines, restored.activeChoiceGeneration, restored.choicesClickable);
    const snapshotFirst = [...snapshotRoot.querySelectorAll(".console-line")][1]
      ?.querySelectorAll(":scope > button.console-choice").length ?? 0;
    snapshotRoot.remove();
    return {
      first,
      separate,
      duplicate,
      long,
      selected,
      html: model.htmlLine(3),
      snapshotFirst,
    };
  });
  assert.equal(result.first.length, 1, JSON.stringify(result));
  assert.equal(result.first[0]?.text, "[1]Test Status (2000/2000)");
  assert.equal(result.first[0]?.disabled, false);
  assert.equal(result.separate.length, 2, JSON.stringify(result));
  assert.deepEqual(result.separate.map(({ text }) => text), ["[1]A  ", "[2]B"]);
  assert.equal(result.duplicate.length, 2, JSON.stringify(result));
  assert.deepEqual(result.duplicate.map(({ text }) => text), ["[1]C  ", "[1]D"]);
  assert.equal(result.long.length, 1, JSON.stringify(result));
  assert.ok((result.long[0]?.height ?? 0) > 22, JSON.stringify(result));
  assert.deepEqual(result.selected, []);
  assert.equal((result.html.match(/<button\b/g) ?? []).length, 1, result.html);
  assert.equal(result.snapshotFirst, 1, JSON.stringify(result));

  const firstButton = page.locator("#console .console-line").nth(1).locator("button.console-choice");
  const firstBox = await firstButton.boundingBox();
  assert.ok(firstBox);
  const points = await page.evaluate(() => {
    const button = document.querySelectorAll(".console-line")[1]?.querySelector("button.console-choice");
    if (!button) return {};
    const result = {};
    const walker = document.createTreeWalker(button, NodeFilter.SHOW_TEXT);
    for (const term of ["Test", " ", "Status", "(2000/2000)"]) {
      let node;
      while ((node = walker.nextNode())) {
        const offset = node.textContent.indexOf(term);
        if (offset < 0) continue;
        const range = document.createRange();
        range.setStart(node, offset);
        range.setEnd(node, offset + term.length);
        const rect = range.getBoundingClientRect();
        result[term] = { x: rect.left + rect.width / 2, y: rect.top + rect.height / 2 };
        break;
      }
      walker.currentNode = button;
    }
    return result;
  });
  for (const term of ["Test", " ", "Status", "(2000/2000)"]) {
    const point = points[term];
    assert.ok(point, `missing text range for ${term}`);
    await page.mouse.move(point.x, point.y);
    assert.equal(await firstButton.evaluate((button) => getComputedStyle(button).outlineStyle), "solid");
    await page.mouse.click(point.x, point.y);
  }
  assert.deepEqual(await page.evaluate(() => globalThis.__automaticSelected), ["1", "1", "1", "1"]);

  const inactive = page.locator("#console .console-line").nth(0).locator("button.console-choice");
  const inactiveBox = await inactive.boundingBox();
  assert.ok(inactiveBox);
  await page.evaluate(() => getSelection().removeAllRanges());
  await page.mouse.move(inactiveBox.x + 1, inactiveBox.y + inactiveBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(inactiveBox.x + inactiveBox.width - 1, inactiveBox.y + inactiveBox.height / 2, { steps: 8 });
  await page.mouse.up();
  assert.equal(await page.evaluate(() => getSelection().toString()), "[9]old");
  assert.deepEqual(await page.evaluate(() => globalThis.__automaticSelected), ["1", "1", "1", "1"]);

  const roundTripPage = await browser.newPage();
  await roundTripPage.goto(new URL("../brera.html", import.meta.url).href);
  await roundTripPage.addScriptTag({ path: bundle });
  const roundTrip = await roundTripPage.evaluate(async (html) => {
    const ops = [];
    let finish;
    const done = new Promise(resolve => { finish = resolve; });
    const runtime = await Brera.createRuntime({ onEvent(event) {
      if (event.type === "outputBatch") ops.push(...event.ops);
      if (event.type === "halt" || event.type === "fault") finish(event);
    } });
    let timer;
    try {
      const literal = html.replaceAll("\\", "\\\\").replaceAll('"', '\\"');
      await runtime.load({ profile: "emuEe", sources: [{
        path: "ERB/ROUNDTRIP.ERB", layer: 0,
        text: `@SYSTEM_TITLE\nHTML_PRINT "${literal}"\nRETURN\n`,
      }] });
      ops.length = 0;
      await runtime.start();
      const end = await Promise.race([done, new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error("HTML roundtrip timed out")), 15_000);
      })]);
      if (end.type !== "halt") throw new Error(JSON.stringify(end));
      const model = new BreraAutomaticChoiceTest.ConsoleModel();
      model.apply(ops);
      model.activateChoices(1, true);
      const root = document.createElement("section");
      document.body.append(root);
      new BreraAutomaticChoiceTest.ConsoleRenderer(root).render(model.lines, model.activeChoiceGeneration, true);
      return [...root.querySelectorAll("button")].map(button => ({
        text: button.textContent, value: button.dataset.input,
        red: [...button.querySelectorAll("span")].some(span => span.style.color === "rgb(255, 0, 0)"),
      }));
    } finally { clearTimeout(timer); await runtime.dispose(); }
  }, result.html);
  assert.deepEqual(roundTrip, [{ text: "[1]Test Status (2000/2000)", value: "1", red: true }]);
} finally {
  await browser.close();
}

console.log("automatic choice browser ok");
