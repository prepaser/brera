import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/tooltip-browser.js";
await build({
  entryPoints: ["web/runtime/console-model.ts"],
  bundle: true,
  format: "iife",
  globalName: "BreraTooltipTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent(
    "<!doctype html><style>.brera-tooltip{position:fixed;white-space:pre-wrap}</style><section id='console'></section>",
  );
  await page.addScriptTag({ path: bundle });
  await page.evaluate(() => {
    const model = new BreraTooltipTest.ConsoleModel();
    const renderer = new BreraTooltipTest.ConsoleRenderer(document.querySelector("#console"));
    renderer.setTooltipImageResolver(async (name) =>
      name === "7"
        ? {
            url: "data:image/gif;base64,R0lGODlhAQABAAAAACw=",
            width: 3,
            height: 2,
          }
        : null,
    );
    model.apply([
      {
        op: "tooltip",
        content: "first<br>second",
        image: false,
        custom: true,
        foreground: 0x112233,
        background: 0x445566,
        delay: 5,
        duration: 100,
        font: "monospace",
        fontSize: 13,
        format: 2,
      },
      { op: "text", text: "target" },
      { op: "newline" },
      {
        op: "tooltip",
        content: "7",
        image: true,
        custom: true,
        foreground: 0,
        background: 0,
        delay: 0,
        duration: 0,
        font: "",
        fontSize: 0,
        format: 0,
      },
      { op: "text", text: "image-target" },
      {
        op: "tooltip",
        content: null,
        image: false,
        custom: true,
        foreground: 0,
        background: 0,
        delay: 0,
        duration: 0,
        font: "",
        fontSize: 0,
        format: 0,
      },
      { op: "newline" },
    ]);
    renderer.render(model.lines);
    globalThis.tooltipRenderer = renderer;
  });
  const targets = page.locator("#console span");
  await targets.nth(0).hover();
  await page.waitForTimeout(15);
  const tooltip = page.locator(".brera-tooltip");
  await tooltip.waitFor();
  await targets.nth(0).evaluate((element) => { element.tabIndex = 0; element.focus(); });
  assert.deepEqual(await tooltip.evaluate((element) => ({
    text: element.textContent,
    color: element.style.color,
    background: element.style.backgroundColor,
    font: getComputedStyle(element).fontFamily.split(",")[0],
    size: element.style.fontSize,
    alignment: element.style.textAlign,
  })), {
    text: "first\nsecond",
    color: "rgb(17, 34, 51)",
    background: "rgb(68, 85, 102)",
    font: "monospace",
    size: "13px",
    alignment: "right",
  });
  assert.equal(await tooltip.evaluate(element => {
    document.documentElement.style.setProperty("--brera-font-override", "serif");
    const game = getComputedStyle(element).fontFamily.split(",")[0];
    document.documentElement.style.setProperty("--brera-font-force", "serif");
    const forced = getComputedStyle(element).fontFamily;
    document.documentElement.style.removeProperty("--brera-font-force");
    document.documentElement.style.removeProperty("--brera-font-override");
    return game + "/" + forced;
  }), "monospace/serif");
  await tooltip.waitFor({ state: "detached", timeout: 500 });

  await targets.nth(1).hover();
  await tooltip.waitFor();
  assert.deepEqual(await tooltip.locator("img").evaluate((element) => ({
    width: element.width,
    height: element.height,
    alt: element.alt,
  })), { width: 3, height: 2, alt: "" });
  await page.evaluate(() => globalThis.tooltipRenderer.render([]));
  await tooltip.waitFor({ state: "detached" });

  await page.evaluate(() => {
    const output = document.createElement("section");
    output.id = "tooltip-keyboard";
    document.body.append(output);
    const model = new BreraTooltipTest.ConsoleModel();
    model.apply([
      {
        op: "tooltip",
        content: "keyboard first",
        image: false,
        custom: false,
        foreground: 0,
        background: 0,
        delay: 0,
        duration: 0,
        font: "",
        fontSize: 0,
        format: 0,
      },
      { op: "button", label: "first choice", value: { type: "int", value: 1 } },
      {
        op: "tooltip",
        content: "keyboard second",
        image: false,
        custom: false,
        foreground: 0,
        background: 0,
        delay: 0,
        duration: 0,
        font: "",
        fontSize: 0,
        format: 0,
      },
      { op: "button", label: "second choice", value: { type: "int", value: 2 } },
      { op: "newline" },
    ]);
    model.activateChoices(1, true);
    const renderer = new BreraTooltipTest.ConsoleRenderer(output);
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    globalThis.keyboardTooltipRenderer = renderer;
  });
  const keyboardChoices = page.locator("#tooltip-keyboard button.console-choice");
  await keyboardChoices.nth(0).focus();
  await tooltip.waitFor();
  assert.equal(await keyboardChoices.nth(0).getAttribute("title"), "keyboard first");
  const firstDescription = await keyboardChoices.nth(0).getAttribute("aria-describedby");
  assert.ok(firstDescription);
  assert.equal(await page.locator(`#${firstDescription}`).textContent(), "keyboard first");
  await keyboardChoices.nth(1).focus();
  await page.waitForFunction(() => document.querySelector(".brera-tooltip")?.textContent === "keyboard second");
  assert.equal(await keyboardChoices.nth(0).getAttribute("aria-describedby"), null);
  const secondDescription = await keyboardChoices.nth(1).getAttribute("aria-describedby");
  assert.ok(secondDescription);
  await keyboardChoices.nth(1).dispatchEvent("pointerleave");
  assert.equal(await page.locator(".brera-tooltip").count(), 1);
  await keyboardChoices.nth(1).blur();
  await tooltip.waitFor({ state: "detached" });
  await page.evaluate(() => globalThis.keyboardTooltipRenderer.render([]));

  await page.setViewportSize({ width: 420, height: 320 });
  await page.evaluate(() => {
    const output = document.createElement("section");
    output.id = "tooltip-resize";
    document.body.append(output);
    const model = new BreraTooltipTest.ConsoleModel();
    const renderer = new BreraTooltipTest.ConsoleRenderer(output);
    model.apply([
      {
        op: "tooltip",
        content: "line1<br>line2<br>line3<br>line4<br>line5<br>line6",
        image: false,
        custom: false,
        foreground: 0,
        background: 0,
        delay: 0,
        duration: 0,
        font: "",
        fontSize: 0,
        format: 0,
      },
      { op: "text", text: "resize-target" },
      { op: "newline" },
    ]);
    renderer.render(model.lines);
    const target = output.querySelector("span");
    if (!target) throw new Error("resize tooltip target was not rendered");
    target.style.position = "fixed";
    target.style.left = "0px";
    target.style.top = "250px";
    globalThis.resizeTooltipRenderer = renderer;
  });
  const resizeTarget = page.locator("#tooltip-resize span");
  await resizeTarget.dispatchEvent("pointerenter", { clientX: 10, clientY: 270 });
  await tooltip.waitFor();
  await page.setViewportSize({ width: 420, height: 180 });
  await page.waitForFunction(() => {
    const element = document.querySelector(".brera-tooltip");
    return element !== null && element.getBoundingClientRect().bottom <= innerHeight + 0.5;
  });
  await page.evaluate(() => {
    globalThis.resizeTooltipRenderer.render([]);
    document.querySelector("#tooltip-resize")?.remove();
  });
  await tooltip.waitFor({ state: "detached" });

  await page.evaluate(() => {
    const output = document.createElement("section");
    output.id = "tooltip-race";
    document.body.append(output);
    const model = new BreraTooltipTest.ConsoleModel();
    const renderer = new BreraTooltipTest.ConsoleRenderer(output);
    globalThis.tooltipResolutions = [];
    renderer.setTooltipImageResolver(
      () => new Promise((resolve) => tooltipResolutions.push(resolve)),
    );
    model.apply([
      {
        op: "tooltip",
        content: "race",
        image: true,
        custom: false,
        foreground: 0,
        background: 0,
        delay: 0,
        duration: 0,
        font: "",
        fontSize: 0,
        format: 0,
      },
      { op: "text", text: "race-target" },
      { op: "newline" },
    ]);
    renderer.render(model.lines);
    globalThis.tooltipRaceRenderer = renderer;
  });
  const raceTarget = page.locator("#tooltip-race span");
  await raceTarget.dispatchEvent("pointerenter", { clientX: 1, clientY: 1 });
  await page.waitForFunction(() => tooltipResolutions.length === 1);
  await raceTarget.dispatchEvent("pointerleave");
  await raceTarget.dispatchEvent("pointerenter", { clientX: 2, clientY: 2 });
  await page.waitForFunction(() => tooltipResolutions.length === 2);
  await page.evaluate(() => {
    tooltipResolutions[1]({
      url: "data:image/gif;base64,R0lGODlhAQABAAAAACw=",
      width: 2,
      height: 2,
    });
  });
  await page.waitForFunction(() => document.querySelector(".brera-tooltip img")?.width === 2);
  await page.evaluate(() => {
    tooltipResolutions[0]({
      url: "data:image/gif;base64,R0lGODlhAQABAAAAACw=",
      width: 1,
      height: 1,
    });
  });
  await page.waitForTimeout(0);
  assert.equal(await tooltip.locator("img").evaluate((element) => element.width), 2);
  await page.evaluate(() => tooltipRaceRenderer.setTooltipImageResolver(undefined));
  await tooltip.waitFor({ state: "detached" });
} finally {
  await browser.close();
}

console.log("tooltip browser ok");
