import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { build } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-choice-browser.js";
await build({
  stdin: {
    contents: 'export { ConsoleModel, ConsoleRenderer } from "./web/runtime/console-model.ts"; export { InputState } from "./web/runtime/input-state.ts";',
    resolveDir: process.cwd(),
    sourcefile: "console-choice-browser-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "BreraChoiceTest",
  platform: "browser",
  outfile: bundle,
});

const css = await readFile("runtime/style.css", "utf8");
const cssWithoutFont = css.replace(/@font-face\s*\{[^}]*\}/gu, "");
const font = await readFile("runtime/fonts/brera-era-mono.woff2", "base64");
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent(`
    <style>${cssWithoutFont}</style>
    <style>@font-face {
      font-family: "Brera Era Mono";
      src: url(data:font/woff2;base64,${font}) format("woff2");
      font-display: block;
    }</style>
    <section id="console" class="console emuera-sized" style="
      --emuera-window-width: 280px;
      --emuera-window-height: 400px;
      --emuera-font-family: 'Brera Era Mono';
    "></section>
  `);
  await page.addScriptTag({ path: bundle });
  await page.evaluate(() => {
    const root = document.createElement("section");
    root.id = "wrapped-choices";
    document.body.append(root);
    const model = new BreraChoiceTest.ConsoleModel();
    model.apply([
      { op: "button", label: "abcdefghijklmnop", value: { type: "int", value: 7 } },
      { op: "newline" },
      { op: "button", label: "next", value: { type: "int", value: 7 } },
      { op: "newline" },
    ]);
    model.activateChoices(1, true);
    const inputs = [];
    const renderer = new BreraChoiceTest.ConsoleRenderer(root, { limit: 20, onInput: value => { inputs.push(value); return true; } });
    renderer.setWrapOptions({ columns: 5, buttonWrap: false, compatiLinefeedAs1739: false });
    renderer.render(model.lines, model.activeChoiceGeneration, true, "integer");
    globalThis.wrapped = { root, model, renderer, inputs };
  });
  const wrapped = page.locator("#wrapped-choices button");
  assert.deepEqual(await wrapped.evaluateAll(buttons => buttons.map(b => b.tabIndex)), [0, -1, -1, -1, 0]);
  assert.equal(await wrapped.nth(0).getAttribute("aria-label"), "abcdefghijklmnop");
  await wrapped.nth(0).focus();
  await page.keyboard.press("Tab");
  assert.equal(await wrapped.nth(4).evaluate(b => b === document.activeElement), true);
  await wrapped.nth(1).click();
  assert.deepEqual(await page.evaluate(() => wrapped.inputs), ["7"]);
  await page.evaluate(() => {
    const { model, renderer } = wrapped;
    renderer.render(model.lines, model.activeChoiceGeneration, false, "integer");
    model.apply([{ op: "text", text: "more" }, { op: "newline" }]);
    renderer.render(model.lines, model.activeChoiceGeneration, true, "integer");
  });
  assert.equal(await wrapped.nth(0).isEnabled(), true);
  assert.equal(await wrapped.nth(0).getAttribute("aria-label"), "abcdefghijklmnop");
  await page.evaluate(() => {
    wrapped.model.apply([{ op: "clear", lines: 1 }]);
    wrapped.renderer.setLimit(3);
    wrapped.renderer.render(wrapped.model.lines, wrapped.model.activeChoiceGeneration, true, "integer");
  });
  assert.deepEqual(await wrapped.evaluateAll(buttons => buttons.map(b => b.tabIndex)), [0, -1, 0]);
  assert.equal(await wrapped.nth(0).getAttribute("aria-label"), "abcdefghijklmnop");
  await page.evaluate(() => globalThis.wrapped.root.remove());
  const grouped = await page.evaluate(() => {
    const root = document.createElement("section");
    document.body.append(root);
    const model = new BreraChoiceTest.ConsoleModel();
    model.apply([
      { op: "buttonGroup", value: { type: "int", value: 7 } },
      { op: "text", text: "first" },
      { op: "newline" },
      { op: "text", text: "second" },
      { op: "buttonGroup", value: null },
      { op: "newline" },
      { op: "button", label: "next", value: { type: "int", value: 8 } },
      { op: "newline" },
    ]);
    model.activateChoices(1, true);
    const renderer = new BreraChoiceTest.ConsoleRenderer(root, { limit: 20, onInput: () => true });
    renderer.render(model.lines, model.activeChoiceGeneration, true, "integer");
    const result = [...root.querySelectorAll("button")].map(button => [button.tabIndex, button.getAttribute("aria-label")]);
    root.remove();
    return result;
  });
  assert.deepEqual(grouped, [[0, "firstsecond"], [-1, "firstsecond"], [0, "next"]]);
  const result = await page.evaluate(async () => {
    await document.fonts.load('15px "Brera Era Mono"');
    const model = new BreraChoiceTest.ConsoleModel();
    model.apply([
      { op: "button", label: "[1] stale", value: { type: "int", value: 1 } },
      { op: "newline" },
    ]);
    model.activateChoices(7, true);
    model.apply([
      { op: "button", label: `[2] active ${"ＡＢＣＤ ".repeat(15)}`, value: { type: "int", value: 2 } },
      { op: "newline" },
    ]);
    model.activateChoices(8, true);
    const selected = [];
    globalThis.selectedInputs = selected;
    const root = document.querySelector("#console");
    const renderer = new BreraChoiceTest.ConsoleRenderer(root, {
      onInput: (value) => {
        selected.push(value);
        return true;
      },
    });
    renderer.render(model.lines, model.activeChoiceGeneration, model.choicesClickable);
    const cacheRoot = document.createElement("section");
    cacheRoot.className = "console emuera-sized";
    cacheRoot.style.cssText = "position:absolute;left:0;top:0;width:200px;height:50px";
    document.body.append(cacheRoot);
    const cacheRenderer = new BreraChoiceTest.ConsoleRenderer(cacheRoot);
    const cacheLine = (type) => ({
      id: 90,
      text: "[7]",
      alignment: "LEFT",
      noBreak: false,
      single: false,
      transient: false,
      segments: [{
        text: "[7]",
        inputGeneration: "cache",
        input: { type, value: type === "int" ? 7n : "7" },
      }],
    });
    cacheRenderer.render([cacheLine("int")], "cache", true);
    const cachedBefore = cacheRoot.querySelector("button")?.dataset.inputType;
    const primitiveInputs = [];
    const inputState = new BreraChoiceTest.InputState(
      window,
      cacheRoot,
      (input) => primitiveInputs.push(input),
      undefined,
      [cacheRoot],
    );
    const dispatchPointer = () => {
      const button = cacheRoot.querySelector("button");
      const rect = button.getBoundingClientRect();
      button.dispatchEvent(new PointerEvent("pointerdown", {
        bubbles: true,
        clientX: rect.left + 1,
        clientY: rect.top + 1,
        button: 0,
      }));
    };
    dispatchPointer();
    cacheRenderer.render([cacheLine("string")], "cache", true);
    const cachedAfter = cacheRoot.querySelector("button")?.dataset.inputType;
    dispatchPointer();
    cacheRenderer.render([cacheLine("int")], "cache", true);
    dispatchPointer();
    inputState.dispose();
    cacheRoot.remove();
    const consoleRect = root.getBoundingClientRect();
    const choices = [...root.querySelectorAll("button.console-choice")].map((button) => {
      const rect = button.getBoundingClientRect();
      const range = document.createRange();
      // With pre-wrap, a trailing space can hang outside the button at a soft wrap.
      const nodes = document.createTreeWalker(button, NodeFilter.SHOW_TEXT);
      let textLeft = Infinity;
      let textRight = -Infinity;
      for (let node = nodes.nextNode(); node; node = nodes.nextNode()) {
        for (const match of node.data.matchAll(/\S+/gu)) {
          range.setStart(node, match.index);
          range.setEnd(node, match.index + match[0].length);
          const bounds = range.getBoundingClientRect();
          textLeft = Math.min(textLeft, bounds.left);
          textRight = Math.max(textRight, bounds.right);
        }
      }
      return {
        value: button.dataset.input,
        disabled: button.disabled,
        rect: [rect.left, rect.top, rect.right, rect.bottom],
        textLeft,
        textRight,
        opacity: getComputedStyle(button).opacity,
        background: getComputedStyle(button).backgroundColor,
      };
    });
    return {
      fontLoaded: document.fonts.check('15px "Brera Era Mono"'),
      consoleRect: [consoleRect.left, consoleRect.top, consoleRect.right, consoleRect.bottom],
      choices,
      selected,
      cachedBefore,
      cachedAfter,
      primitiveInputs: primitiveInputs.map(({ buttonValue, buttonText }) => ({
        buttonValue: String(buttonValue),
        buttonText,
      })),
    };
  });
  await page.locator("button.console-choice:disabled").hover();
  const disabledHover = await page.locator("button.console-choice:disabled").evaluate((button) => ({
    opacity: getComputedStyle(button).opacity,
    background: getComputedStyle(button).backgroundColor,
    outline: getComputedStyle(button).outlineStyle,
  }));
  assert.equal(result.fontLoaded, true);
  assert.equal(result.choices.length, 2);
  const stale = result.choices.find(({ value }) => value === "1");
  const active = result.choices.find(({ value }) => value === "2");
  assert.ok(stale && active);
  assert.equal(stale.disabled, true);
  assert.deepEqual(disabledHover, {
    opacity: "1",
    background: "rgba(0, 0, 0, 0)",
    outline: "none",
  });
  assert.equal(active.disabled, false);
  assert.equal(result.cachedBefore, "int");
  assert.equal(result.cachedAfter, "string");
  assert.deepEqual(result.primitiveInputs, [
    { buttonValue: "7", buttonText: null },
    { buttonValue: "0", buttonText: "7" },
    { buttonValue: "7", buttonText: null },
  ]);
  assert.ok(active.rect[2] > active.rect[0] && active.rect[3] > active.rect[1]);
  assert.ok(active.rect[0] >= result.consoleRect[0] - 1);
  assert.ok(active.rect[1] >= result.consoleRect[1] - 1);
  assert.ok(active.rect[2] <= result.consoleRect[2] + 1);
  assert.ok(active.rect[3] <= result.consoleRect[3] + 1);
  assert.ok(active.textLeft >= active.rect[0] - 1);
  assert.ok(active.textRight > active.textLeft);
  assert.ok(active.textRight <= active.rect[2] + 1);
  const activeBox = await page.locator("button.console-choice:not(:disabled)").boundingBox();
  assert.ok(activeBox);
  await page.locator("button.console-choice:not(:disabled)").evaluate((button) => {
    const row = button.closest(".console-line");
    row.style.position = "relative";
    const rect = button.getBoundingClientRect();
    const parent = row.getBoundingClientRect();
    const span = document.createElement("span");
    Object.assign(span.style, {
      position: "absolute",
      left: `${rect.left - parent.left + rect.width / 2 - 5}px`,
      top: `${rect.top - parent.top + rect.height / 2 - 5}px`,
      width: "10px",
      height: "10px",
    });
    row.append(span);
  });
  await page.mouse.click(activeBox.x + activeBox.width / 2, activeBox.y + activeBox.height / 2);
  const disabledBox = await page.locator("button.console-choice:disabled").boundingBox();
  assert.ok(disabledBox);
  await page.mouse.click(disabledBox.x + disabledBox.width / 2, disabledBox.y + disabledBox.height / 2);
  for (const reverse of [false, true]) {
    await page.evaluate(() => getSelection().removeAllRanges());
    const left = disabledBox.x + 1;
    const right = disabledBox.x + disabledBox.width - 1;
    const y = disabledBox.y + disabledBox.height / 2;
    await page.mouse.move(reverse ? right : left, y);
    await page.mouse.down();
    await page.mouse.move(reverse ? left : right, y, { steps: 12 });
    await page.mouse.up();
    assert.equal(await page.evaluate(() => getSelection().toString()), "[1] stale", "historical choice text must remain selectable by dragging");
    assert.deepEqual(await page.evaluate(() => globalThis.selectedInputs), ["2"], "dragging a historical choice must not submit input");
  }
  await page.evaluate(() => getSelection().removeAllRanges());
  const reboundButtons = await page.evaluate(() => {
    const reboundRoot = document.createElement("section");
    const reboundIslandRoot = document.createElement("section");
    reboundRoot.id = "rebound-console";
    reboundIslandRoot.id = "rebound-island";
    document.body.append(reboundRoot);
    document.body.append(reboundIslandRoot);
    const source = new BreraChoiceTest.ConsoleModel();
    source.apply([
      { op: "button", label: "historical", value: { type: "int", value: 1 } },
      { op: "newline" },
    ]);
    source.activateChoices(1, true, "integer:old");
    source.apply([
      {
        op: "htmlIsland",
        ops: [{ op: "button", label: "island", value: { type: "int", value: 11 } }],
      },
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
        color: 0,
        relative: true,
        margin: [],
        marginPx: [],
        padding: [0, 0, 0, 0],
        paddingPx: [true, true, true, true],
        border: [0, 0, 0, 0],
        borderPx: [true, true, true, true],
        radius: [0, 0, 0, 0],
        radiusPx: [true, true, true, true],
        borderColors: [0, 0, 0, 0],
        head: "<div>",
        ops: [{ op: "button", label: "division", value: { type: "int", value: 12 } }],
      },
      { op: "button", label: "active", value: { type: "int", value: 2 } },
      { op: "newline" },
    ]);
    source.activateChoices(2, true, "integer:current");
    const restored = new BreraChoiceTest.ConsoleModel();
    restored.restore(source.snapshot());
    restored.suspendChoices();
    restored.apply([{ op: "reuse", text: "Invalid input" }]);
    restored.activateChoices(3, true, "integer:current");
    const renderer = new BreraChoiceTest.ConsoleRenderer(reboundRoot, { onInput: () => true });
    const islandRenderer = new BreraChoiceTest.ConsoleRenderer(reboundIslandRoot, { onInput: () => true });
    renderer.render(restored.lines, restored.activeChoiceGeneration, restored.choicesClickable);
    islandRenderer.render(
      restored.islandLines,
      restored.activeChoiceGeneration,
      restored.choicesClickable,
    );
    const describe = (root) => [...root.querySelectorAll("button.console-choice")].map((button) => ({
      value: button.dataset.input,
      generation: button.dataset.inputGeneration,
      disabled: button.disabled,
    }));
    return { root: describe(reboundRoot), island: describe(reboundIslandRoot) };
  });
  assert.deepEqual(reboundButtons.root, [
    { value: "1", generation: "0", disabled: true },
    { value: "12", generation: "3", disabled: false },
    { value: "2", generation: "3", disabled: false },
  ]);
  assert.deepEqual(reboundButtons.island, [
    { value: "11", generation: "3", disabled: false },
  ]);
  assert.deepEqual(await page.evaluate(() => globalThis.selectedInputs), ["2"]);

  const app = await browser.newPage();
  await app.goto(new URL("../brera.html", import.meta.url).href);
  await app.evaluate(() => {
    const source = [
      "@SYSTEM_TITLE", "PRINTL [0] Old menu", "INPUT", "PRINTL [1] Current menu",
      "$RETRY", "INPUT", "IF RESULT == 9999", "REUSELASTLINE Invalid input", "GOTO RETRY",
      "ELSEIF RESULT == -1", "CLEARLINE 1", "GOTO RETRY",
      "ELSEIF RESULT == 2", "PRINTW Invalid input", "GOTO RETRY",
      "ELSEIF RESULT == 3", "BREAKBUTTON", "GOTO RETRY",
      "ELSEIF RESULT != 1", "GOTO RETRY", "ENDIF",
      "PRINTL Next context", "INPUT", "PRINTL [2] Integer menu", "INPUT",
      "REUSELASTLINE String prompt", "INPUTS", "PRINTL [3] After wait", "PRINTW Continue",
      "REDRAW 0", "INPUT", "REDRAW 1", "PRINTL Done", "RETURN",
    ].join("\n");
    const file = {
      kind: "file", name: "TEST.ERB",
      async getFile() { return new File([source], this.name); },
    };
    globalThis.showDirectoryPicker = async () => ({
      kind: "directory", name: "choice-retry",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException("missing", "NotFoundError");
      },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    });
  });
  await app.locator("#select-folder").click();
  await app.locator("#start-project").click();
  const waiting = () => app.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  const submit = async (value) => {
    const generation = await app.locator("#status").getAttribute("data-input-generation");
    await app.locator("#command-input").fill(value);
    await app.locator("#input-line").evaluate(form => form.requestSubmit());
    await app.waitForFunction(previous => {
      const status = document.querySelector("#status");
      return status?.textContent === "Waiting input" && status.dataset.inputGeneration !== previous;
    }, generation);
  };
  await waiting();
  await app.locator("#open-settings").click();
  await app.locator("#setting-quick-save-mode").selectOption("browser");
  await app.locator("#open-settings").click();
  await app.locator('button.console-choice[data-input="0"]').click();
  await app.locator('button.console-choice[data-input="1"]:enabled').waitFor();
  for (const invalid of ["9999", "-1", "5555", "2"]) {
    await submit(invalid);
    if (invalid === "2") {
      assert.equal(await app.locator("#status").getAttribute("data-input-kind"), "enterKey");
      assert.equal(await app.locator("button.console-choice:enabled").count(), 0);
      await submit("");
    }
    assert.equal(await app.locator('button.console-choice[data-input="0"]').isDisabled(), true);
    assert.equal(await app.locator('button.console-choice[data-input="1"]').isEnabled(), true);
    const generation = await app.locator("#status").getAttribute("data-input-generation");
    assert.equal(await app.locator('button.console-choice[data-input="1"]').getAttribute("data-input-generation"), generation);
  }
  await submit("3");
  assert.equal(await app.locator("button.console-choice:enabled").count(), 0, "BREAKBUTTON must invalidate choices even at the same INPUT site");
  await submit("1");
  await app.waitForFunction(() => document.querySelector("#console")?.textContent.includes("Next context"));
  await waiting();
  assert.equal(await app.locator("button.console-choice:enabled").count(), 0, "a new context must not revive the previous menu");
  await submit("0");
  await submit("2");
  assert.equal(await app.locator("#status").getAttribute("data-input-kind"), "string");
  assert.equal(await app.locator("button.console-choice:enabled").count(), 0, "INPUTS must not reuse integer choices");
  await submit("finish");
  assert.equal(await app.locator("#status").getAttribute("data-input-kind"), "enterKey");
  assert.equal(await app.locator("button.console-choice:enabled").count(), 0);
  await app.locator("#quick-save").click();
  await app.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.startsWith("Quick saved"));
  assert.equal(await app.locator("#command-input").evaluate(input => input === document.activeElement), true, "Quick Save must leave Enter available for the pending wait");
  await submit("");
  assert.equal(await app.locator('button.console-choice[data-input="3"]').isEnabled(), true, "a wait must not consume pending choices");
  await app.locator("#quick-load").click();
  await app.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Quick loaded");
  await waiting();
  assert.equal(await app.locator("#status").getAttribute("data-input-kind"), "enterKey");
  assert.equal(await app.locator("button.console-choice:enabled").count(), 0);
  await submit("");
  assert.equal(await app.locator('button.console-choice[data-input="3"]').isEnabled(), true, "pending choices must survive restoring a wait");
  await app.locator("#quick-save").click();
  await app.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.startsWith("Quick saved"));
  await app.locator("#quick-load").click();
  await app.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Quick loaded");
  assert.equal(await app.locator('button.console-choice[data-input="3"]').isEnabled(), true, "quick load must restore clickable choices with REDRAW 0");
  await app.locator('button.console-choice[data-input="3"]').click();
  await app.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
  assert.match(await app.locator("#console").innerText(), /Done/);
} finally {
  await browser.close();
}

console.log("console choices browser ok");
