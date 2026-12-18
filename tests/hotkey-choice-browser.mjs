import assert from "node:assert/strict";

import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  for (const key of ["Enter", "Space"]) {
    const page = await browser.newPage();
    await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await page.evaluate(() => {
      const files = new Map(Object.entries({
        "TEST.ERB": '@SYSTEM_TITLE\nRESULT = HOTKEY_STATE_INIT(1)\nPRINTBUTTON "Pick", 7\nINPUT\nPRINTFORML result={RESULT}\nINPUT\nRETURN\n',
        "HOTKEY.ERB": "@HOTKEY(KEY)\nRETURN -1\n",
        "emuera.config": "UseKeyMacro:YES\n",
      }).map(([name, text]) => [name, { kind: "file", name, async getFile() { return new File([text], name, { lastModified: 1 }); } }]));
      window.showDirectoryPicker = async () => ({
        kind: "directory", name: "fixture",
        async getFileHandle(name) { if (files.has(name)) return files.get(name); throw new DOMException("missing", "NotFoundError"); },
        async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
        async *entries() { yield* files; },
      });
    });
    await page.locator("#select-folder").click();
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
    const command = page.locator("#command-input");
    await command.focus();
    await command.dispatchEvent("keydown", { key: "d", ctrlKey: true, isComposing: true });
    assert.equal(await page.locator("#status").textContent(), "Waiting input");
    await page.keyboard.press("Control+d");
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hotkeys on");
    await page.keyboard.press("3");
    assert.equal(await command.inputValue(), "3");
    await page.locator("button.console-choice").first().focus();
    await page.evaluate(() => {
      const range = document.createRange();
      range.selectNodeContents(document.querySelector("button.console-choice"));
      const selection = window.getSelection();
      selection.removeAllRanges();
      selection.addRange(range);
      window.addEventListener("keydown", (event) => {
        if (event.ctrlKey && event.key === "c") window.copyPrevented = event.defaultPrevented;
      });
    });
    assert.equal(await page.evaluate(() => window.getSelection().toString()), "Pick");
    await page.keyboard.press("Control+c");
    assert.equal(await page.evaluate(() => window.copyPrevented), false);
    await page.keyboard.press(key);
    await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("result="));
    assert.match(await page.locator("#console").innerText(), /result=7/);
    assert.equal(await page.locator("#command-input").inputValue(), "");
    await page.close();
  }

  const page = await browser.newPage();
  await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const files = new Map(Object.entries({
      "TEST.ERB": '@SYSTEM_TITLE\nRESULT = HOTKEY_STATE_INIT(1)\nPRINTBUTTON "First", 7\nPRINTBUTTON "Second", 8\nINPUT\nRETURN\n',
      "HOTKEY.ERB": "@HOTKEY(KEY)\nRETURN -1\n",
      "emuera.config": "UseKeyMacro:YES\n",
    }).map(([name, text]) => [name, { kind: "file", name, async getFile() { return new File([text], name, { lastModified: 1 }); } }]));
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "fixture",
      async getFileHandle(name) { if (files.has(name)) return files.get(name); throw new DOMException("missing", "NotFoundError"); },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield* files; },
    });
  });
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await page.locator("#command-input").blur();
  await page.keyboard.press("Control+d");
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hotkeys on");
  const choices = page.locator("button.console-choice");
  await choices.nth(0).focus();
  await page.keyboard.press("Tab");
  await page.waitForFunction(() => document.activeElement?.textContent === "Second");
  await page.keyboard.press("Shift+Tab");
  await page.waitForFunction(() => document.activeElement?.textContent === "First");
  await choices.nth(0).blur();
  await page.keyboard.press("Tab");
  await page.waitForFunction(() => document.activeElement?.textContent === "Second");
  await page.close();

  const queued = await browser.newPage({ viewport: { width: 1400, height: 1000 } });
  await queued.addInitScript(() => {
    const descriptor = Object.getOwnPropertyDescriptor(Worker.prototype, "onmessage");
    Object.defineProperty(Worker.prototype, "onmessage", {
      configurable: true,
      get: descriptor.get,
      set(callback) {
        return descriptor.set.call(this, (event) => {
          if (globalThis.holdWorkerResponses) (globalThis.workerResponses ??= []).push(() => callback.call(this, event));
          else callback.call(this, event);
        });
      },
    });
  });
  await queued.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
  await queued.evaluate(() => {
    const files = new Map(Object.entries({
      "TEST.ERB": '@SYSTEM_TITLE\nRESULT = HOTKEY_STATE_INIT(1)\nPRINTBUTTON "First", 7\nPRINTBUTTON "Second", 8\nPRINTBUTTON "Third", 9\nPRINTL\nREPEAT 100\nPRINTFORML Line {COUNT}\nREND\nINPUT\nRETURN\n',
      "HOTKEY.ERB": "@HOTKEY(KEY)\nRETURN -1\n",
      "emuera.config": "UseKeyMacro:YES\n",
    }).map(([name, text]) => [name, { kind: "file", name, async getFile() { return new File([text], name, { lastModified: 1 }); } }]));
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "fixture",
      async getFileHandle(name) { if (files.has(name)) return files.get(name); throw new DOMException("missing", "NotFoundError"); },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield* files; },
    });
  });
  await queued.locator("#select-folder").click();
  await queued.locator("#start-project").click();
  await queued.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await queued.locator("#command-input").blur();
  await queued.keyboard.press("Control+d");
  await queued.waitForFunction(() => document.querySelector("#status")?.textContent === "Hotkeys on");
  const queuedChoices = queued.locator("button.console-choice");

  await queued.locator("#open-settings").click();
  await queued.evaluate(async () => {
    await document.fonts.ready;
    await new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
  });
  await queuedChoices.nth(0).focus();
  await queued.waitForFunction(() => document.activeElement === document.querySelector("button.console-choice"));
  await queued.keyboard.press("Shift+Tab");
  await queued.waitForFunction(() => document.activeElement?.tagName === "SUMMARY" && document.activeElement.textContent.includes("Third-party notices"));
  await queued.locator("#open-settings").click();

  await queuedChoices.nth(0).focus();
  await queued.locator("#console").evaluate((element) => { element.scrollTop = 0; });
  await queued.keyboard.press("ArrowDown");
  await queued.waitForFunction(() => document.querySelector("#console").scrollTop > 0);

  const holdResponses = () => queued.evaluate(() => {
    globalThis.workerResponses = [];
    globalThis.holdWorkerResponses = true;
  });
  const releaseResponses = () => queued.evaluate(() => {
    globalThis.holdWorkerResponses = false;
    for (const response of globalThis.workerResponses ?? []) response();
    globalThis.workerResponses = [];
  });
  await queuedChoices.nth(0).focus();
  await holdResponses();
  await queued.keyboard.press("Tab");
  await queued.waitForFunction(() => (globalThis.workerResponses?.length ?? 0) > 0);
  await queued.keyboard.press("Tab");
  await releaseResponses();
  await queued.waitForFunction(() => document.activeElement?.textContent === "Third");

  await queuedChoices.nth(0).focus();
  await holdResponses();
  await queued.keyboard.press("Tab");
  await queued.waitForFunction(() => (globalThis.workerResponses?.length ?? 0) > 0);
  await queued.locator("#open-settings").click();
  const selected = await queued.evaluate(() => document.activeElement?.id);
  assert.equal(selected, "setting-keyboard-macros");
  await releaseResponses();
  await queued.waitForTimeout(300);
  assert.equal(await queued.evaluate(() => document.activeElement?.id), selected);
  await queued.close();
} finally {
  await browser.close();
}
