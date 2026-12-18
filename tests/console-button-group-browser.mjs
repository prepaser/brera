import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { build } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-button-group-browser.js";
await build({
  stdin: {
    contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts";',
    resolveDir: process.cwd(),
    sourcefile: "console-button-group-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraButtonGroupTest",
  platform: "browser",
  outfile: bundle,
});

const css = await readFile("runtime/style.css", "utf8");
const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 720, height: 420 } });
  await page.setContent(`
    <style>${css}</style>
    <section id="console" class="console emuera-sized" style="
      --emuera-window-width: 680px;
      --emuera-window-height: 320px;
      --emuera-font-family: monospace;
      --emuera-font-size: 18px;
      --emuera-line-height: 1.25;
    "></section>
  `);
  await page.addScriptTag({ path: bundle });

  const result = await page.evaluate(() => {
    const int = (value) => ({ type: "int", value });
    const groupedOps = [
      { op: "buttonGroup", value: int(0) },
      { op: "space", width: 100, widthPx: false },
      { op: "text", text: "Label: Value" },
      { op: "space", width: 100, widthPx: false },
      { op: "color", rgb: 0xffd166 },
      { op: "text", text: "[Change]" },
      { op: "buttonGroup", value: null },
      { op: "newline" },
    ];
    const root = document.querySelector("#console");
    if (!root) throw new Error("console root is missing");
    const selected = [];
    globalThis.__buttonGroupSelected = selected;
    const model = new BreraButtonGroupTest.ConsoleModel();
    model.apply(groupedOps);
    model.activateChoices(1, true);
    const renderer = new BreraButtonGroupTest.ConsoleRenderer(root, {
      onInput: (value, event) => {
        selected.push({ value, target: event.target instanceof Element ? event.target.className : "" });
        return true;
      },
    });
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);

    const line = root.querySelector(".console-line");
    const groupButton = root.querySelector("button.console-choice");
    const spaces = [...root.querySelectorAll("button.console-choice .console-space")];
    const describe = (button) => ({
      count: button?.querySelectorAll(":scope > span").length ?? 0,
      text: button?.textContent ?? "",
      value: button?.dataset.input ?? null,
      disabled: button?.disabled ?? true,
      html: button?.outerHTML ?? "",
      color: button?.querySelector("span:last-child")?.style.color ?? "",
    });
    const grouped = {
      lineButtons: line?.querySelectorAll(":scope > button.console-choice").length ?? 0,
      nestedButtons: line?.querySelectorAll("button button").length ?? 0,
      button: describe(groupButton),
      spaceCount: spaces.length,
      html: model.htmlLine(0),
    };

    const adjacent = new BreraButtonGroupTest.ConsoleModel();
    adjacent.apply([
      { op: "buttonGroup", value: int(0) },
      { op: "text", text: "A" },
      { op: "buttonGroup", value: null },
      { op: "buttonGroup", value: int(0) },
      { op: "text", text: "B" },
      { op: "buttonGroup", value: null },
      { op: "newline" },
    ]);
    adjacent.activateChoices(2, true);
    const adjacentRoot = document.createElement("section");
    adjacentRoot.className = "console emuera-sized";
    document.body.append(adjacentRoot);
    const adjacentRenderer = new BreraButtonGroupTest.ConsoleRenderer(adjacentRoot);
    adjacentRenderer.render(adjacent.lines, adjacent.activeChoiceGeneration, adjacent.choicesClickable);

    const stale = new BreraButtonGroupTest.ConsoleModel();
    stale.apply([
      { op: "buttonGroup", value: int(7) },
      { op: "text", text: "disabled" },
      { op: "buttonGroup", value: null },
      { op: "newline" },
    ]);
    stale.activateChoices(3, true);
    stale.apply([
      { op: "buttonGroup", value: int(8) },
      { op: "text", text: "enabled" },
      { op: "buttonGroup", value: null },
      { op: "newline" },
    ]);
    stale.activateChoices(4, true);
    const staleRoot = document.createElement("section");
    staleRoot.className = "console emuera-sized";
    document.body.append(staleRoot);
    const staleRenderer = new BreraButtonGroupTest.ConsoleRenderer(staleRoot, {
      onInput: (value) => {
        selected.push({ value, target: "stale" });
        return true;
      },
    });
    staleRenderer.render(stale.lines, stale.activeChoiceGeneration, stale.choicesClickable);

    const partial = new BreraButtonGroupTest.ConsoleModel();
    partial.apply([
      { op: "buttonGroup", value: int(11) },
      { op: "space", width: 100, widthPx: false },
      { op: "text", text: "Label" },
    ]);
    partial.activateChoices(5, true);
    const partialSnapshot = partial.snapshot();
    const restoredPartial = new BreraButtonGroupTest.ConsoleModel();
    restoredPartial.restore(partialSnapshot);
    const restoredPartialState = restoredPartial.snapshot();
    restoredPartial.apply([
      { op: "space", width: 100, widthPx: false },
      { op: "color", rgb: 0xffffff },
      { op: "text", text: "[Change]" },
      { op: "buttonGroup", value: null },
      { op: "newline" },
    ]);
    restoredPartial.activateChoices(5, true);

    const completed = new BreraButtonGroupTest.ConsoleModel();
    completed.apply(groupedOps);
    const completedSnapshot = completed.snapshot();
    const restoredCompleted = new BreraButtonGroupTest.ConsoleModel();
    restoredCompleted.restore(completedSnapshot);

    const partialRoot = document.createElement("section");
    partialRoot.className = "console emuera-sized";
    document.body.append(partialRoot);
    const partialRenderer = new BreraButtonGroupTest.ConsoleRenderer(partialRoot);
    partialRenderer.render(
      restoredPartial.lines,
      restoredPartial.activeChoiceGeneration,
      restoredPartial.choicesClickable,
    );

    return {
      grouped,
      adjacentButtons: adjacentRoot.querySelectorAll("button.console-choice").length,
      adjacentNestedButtons: adjacentRoot.querySelectorAll("button button").length,
      staleButtons: [...staleRoot.querySelectorAll("button.console-choice")].map((button) => ({
        text: button.textContent,
        value: button.dataset.input,
        disabled: button.disabled,
      })),
      partial: {
        buttons: partialRoot.querySelectorAll("button.console-choice").length,
        nestedButtons: partialRoot.querySelectorAll("button button").length,
        text: partialRoot.textContent,
        activeGeneration: restoredPartialState.activeChoiceGeneration,
        groupValue: restoredPartialState.buttonGroup?.value ?? null,
      },
      completedHtml: restoredCompleted.htmlLine(0),
      selected,
    };
  });

  assert.equal(result.grouped.lineButtons, 1);
  assert.equal(result.grouped.nestedButtons, 0);
  assert.equal(result.grouped.button.value, "0");
  assert.equal(result.grouped.button.disabled, false);
  assert.equal(result.grouped.button.text, "Label: Value[Change]");
  assert.equal(result.grouped.spaceCount, 2);
  assert.match(result.grouped.button.color, /rgb\(255, 209, 102\)|#ffd166/i);
  assert.doesNotMatch(result.grouped.html, /<button[^>]*>[^]*<button/u);
  assert.equal((result.grouped.html.match(/<button\b/g) ?? []).length, 1);
  assert.equal((result.grouped.html.match(/<shape type='space'/g) ?? []).length, 2);
  assert.equal(result.adjacentButtons, 2);
  assert.equal(result.adjacentNestedButtons, 0);
  assert.deepEqual(result.staleButtons, [
    { text: "disabled", value: "7", disabled: true },
    { text: "enabled", value: "8", disabled: false },
  ]);
  assert.equal(result.partial.buttons, 1);
  assert.equal(result.partial.nestedButtons, 0);
  assert.equal(result.partial.text, "Label[Change]");
  assert.equal(result.partial.activeGeneration, "5");
  assert.deepEqual(result.partial.groupValue, { type: "int", value: 11 });
  assert.equal((result.completedHtml.match(/<button\b/g) ?? []).length, 1);

  const gaps = page.locator("#console button.console-choice .console-space");
  assert.equal(await gaps.count(), 2);
  await gaps.nth(0).hover();
  const hover = await page.locator("#console button.console-choice").evaluate((button) => ({
    background: getComputedStyle(button).backgroundColor,
    outline: getComputedStyle(button).outlineStyle,
  }));
  assert.notEqual(hover.background, "rgba(0, 0, 0, 0)");
  assert.notEqual(hover.outline, "none");
  await gaps.nth(0).click();
  await gaps.nth(1).click();
  const disabled = page.locator("section:nth-of-type(3) button.console-choice:disabled");
  assert.equal(await disabled.count(), 1);
  await disabled.click({ force: true });
  assert.deepEqual(await page.evaluate(() => globalThis.__buttonGroupSelected), [
    { value: "0", target: "console-space" },
    { value: "0", target: "console-space" },
  ]);
  await page.evaluate(() => {
    const element = document.createElement("section");
    element.id = "group-image";
    element.className = "console";
    element.style.cssText = "position:fixed;top:0;left:0;width:400px;height:80px;z-index:100";
    document.body.append(element);
    const model = new BreraButtonGroupTest.ConsoleModel();
    model.apply([
      { op: "buttonGroup", value: { type: "int", value: 4 } },
      { op: "text", text: "image group" },
      { op: "image", source: "normal", buttonSource: "hover", mappingSource: "map", height: 20, heightPx: true, width: 20, widthPx: true, y: 0, yPx: true, alt: "image", value: { type: "int", value: 4 } },
      { op: "buttonGroup", value: null },
      { op: "newline" },
    ]);
    model.activateChoices(7, true);
    globalThis.groupImageClicks = [];
    const renderer = new BreraButtonGroupTest.ConsoleRenderer(element, { onInput(value, event, color) {
      void color.then(map => groupImageClicks.push({ value, map }));
      return true;
    } });
    renderer.setImageResolver(async name => {
      const canvas = document.createElement("canvas");
      canvas.width = canvas.height = 2;
      const ctx = canvas.getContext("2d");
      ctx.fillStyle = name === "map" ? "#123456" : name === "hover" ? "#00ff00" : "#ff0000";
      ctx.fillRect(0, 0, 2, 2);
      const url = canvas.toDataURL();
      if (name === "hover") globalThis.groupHoverUrl = url;
      return { url, width: 2, height: 2, x: 0, y: 0 };
    });
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
  });
  await page.waitForFunction(() => globalThis.groupHoverUrl && document.querySelector("#group-image img"));
  await page.locator("#group-image button > span").first().hover();
  await page.waitForFunction(() => document.querySelector("#group-image img")?.src === globalThis.groupHoverUrl);
  await page.locator("#group-image .console-image").click();
  await page.waitForFunction(() => groupImageClicks.length === 1);
  assert.deepEqual(await page.evaluate(() => groupImageClicks), [{ value: "4", map: 0x123456 }]);
} finally {
  await browser.close();
}

console.log("console button group browser ok");
