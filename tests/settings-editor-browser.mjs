import assert from "node:assert/strict";

import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();

try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const source = [
      ...Array.from({ length: 300 }, (_, index) => `#DIM PAGETEST${String(index).padStart(3, "0")}`),
      "@SYSTEM_TITLE",
      'PRINTL "settings editor fixture"',
      "INPUT",
      "RETURN",
      "",
    ].join("\n");
    const file = {
      kind: "file",
      name: "TEST.ERB",
      async getFile() {
        return new File([source], this.name, { lastModified: 1 });
      },
    };
    const root = {
      kind: "directory",
      name: "settings-editor-fixture",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async getDirectoryHandle(name) {
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async *entries() {
        yield [file.name, file];
      },
    };
    window.showDirectoryPicker = async () => root;
  });

  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  const editorButton = page.locator("#open-editor");
  const settingsButton = page.locator("#open-settings");
  const editorPanel = page.locator("#editor-panel");
  const settingsPanel = page.locator("#settings-panel");

  assert.equal(await editorButton.isVisible(), true);
  assert.equal(await editorButton.isEnabled(), true);

  await editorButton.click();
  await page.waitForFunction(() => document.querySelector("#editor-panel")?.hidden === false);
  await page.waitForFunction(() => /variables/i.test(document.querySelector("#editor-status")?.textContent ?? ""));
  assert.equal(await settingsPanel.isHidden(), true);
  assert.equal(await page.locator("#open-settings").getAttribute("aria-expanded"), "false");
  assert.equal(await editorButton.evaluate((element) => element.classList.contains("active")), true);

  const filter = page.locator("#editor-var-filter");
  const rows = page.locator(".editor-var-row");
  const previous = page.locator("#editor-vars-prev");
  const next = page.locator("#editor-vars-next");
  assert.ok(await rows.count() <= 100, "opening the editor must bound variable rows");
  assert.equal(await page.locator("#editor-stack-frame option").count(), 0, "source options should wait for the source tab");
  await filter.fill("PAGETEST");
  await page.waitForFunction(() => document.querySelectorAll(".editor-var-row").length === 100 && document.querySelector(".editor-var-name")?.textContent.startsWith("PAGETEST"));
  const firstName = await rows.first().locator(".editor-var-name").textContent();
  assert.match(firstName, /^PAGETEST\d{3}$/);
  await rows.first().locator("input").fill("7");
  await next.click();
  await page.waitForFunction(first => document.querySelector(".editor-var-name")?.textContent !== first && document.querySelectorAll(".editor-var-row").length === 100, firstName);
  const secondName = await rows.first().locator(".editor-var-name").textContent();
  assert.notEqual(secondName, firstName);
  await rows.first().locator("input").fill("8");
  await page.locator("#editor-vars-apply").click();
  await page.waitForFunction(() => document.querySelector("#editor-status")?.textContent?.includes("applied"));
  await previous.click();
  await page.waitForFunction(first => document.querySelector(".editor-var-name")?.textContent === first, firstName);
  assert.equal(await rows.first().locator("input").inputValue(), "7");
  await filter.fill(secondName);
  await page.waitForFunction(name => document.querySelectorAll(".editor-var-row").length === 1 && document.querySelector(".editor-var-name")?.textContent === name, secondName);
  assert.equal(await rows.first().locator("input").inputValue(), "8");
  await filter.fill("");

  await page.locator("#editor-tab-source-btn").click();
  const sourceEditor = page.locator("#editor-source");
  await page.waitForFunction(() => document.querySelector("#editor-source")?.readOnly === false);
  await sourceEditor.fill('@SYSTEM_TITLE\nPRINTL "unsaved panel draft"\nINPUT\nRETURN\n');

  // Opening Settings must close the editor before the panel is shown.
  await settingsButton.click();
  assert.equal(await editorPanel.isHidden(), true);
  assert.equal(await settingsPanel.isVisible(), true);
  assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("editor-open")), false);
  assert.equal(await settingsButton.getAttribute("aria-expanded"), "true");
  assert.equal(await editorButton.evaluate((element) => element.classList.contains("active")), false);

  // Close Settings, reopen the editor, and retain the draft while switching panels.
  await settingsButton.click();
  assert.equal(await settingsPanel.isHidden(), true);
  assert.equal(await settingsButton.getAttribute("aria-expanded"), "false");
  await editorButton.click();
  await page.waitForFunction(() => document.querySelector("#editor-panel")?.hidden === false);
  await page.waitForFunction(() => document.querySelector("#editor-source")?.value.includes("unsaved panel draft"));
  assert.equal(await editorButton.evaluate((element) => element.classList.contains("active")), true);
  assert.equal(await sourceEditor.inputValue(), '@SYSTEM_TITLE\nPRINTL "unsaved panel draft"\nINPUT\nRETURN\n');

  // The reverse transition must also leave one panel active at a time.
  await settingsButton.click();
  assert.equal(await editorPanel.isHidden(), true);
  assert.equal(await settingsPanel.isVisible(), true);
  assert.equal(await page.locator("#open-settings").getAttribute("aria-expanded"), "true");
  assert.equal(await editorButton.evaluate((element) => element.classList.contains("active")), false);
  await editorButton.click();
  await page.waitForFunction(() => document.querySelector("#editor-panel")?.hidden === false);
  await page.waitForFunction(() => document.querySelector("#editor-source")?.value.includes("unsaved panel draft"));
  assert.equal(await settingsPanel.isHidden(), true);
  assert.equal(await settingsButton.getAttribute("aria-expanded"), "false");
  assert.equal(await settingsButton.evaluate(element => element.classList.contains("active")), false);
  assert.equal(await sourceEditor.inputValue(), '@SYSTEM_TITLE\nPRINTL "unsaved panel draft"\nINPUT\nRETURN\n');
  await page.locator("#close-editor").click();
  assert.equal(await editorPanel.isHidden(), true);
  assert.equal(await editorButton.evaluate((element) => element.classList.contains("active")), false);

  await settingsButton.click();
  await page.keyboard.press("Escape");
  assert.equal(await settingsPanel.isHidden(), true);
  await page.waitForFunction(() => document.activeElement?.id === "open-settings");

  await page.setViewportSize({ width: 640, height: 720 });
  await editorButton.click();
  const mobile = await editorPanel.evaluate((element) => {
    const rect = element.getBoundingClientRect();
    return { x: rect.x, y: rect.y, width: rect.width, height: rect.height, position: getComputedStyle(element).position };
  });
  assert.deepEqual(mobile, { x: 0, y: 0, width: 640, height: 720, position: "fixed" });
  assert.equal(await page.locator(".editor-resize-handle").isVisible(), false);
  await page.keyboard.press("Escape");
  assert.equal(await editorPanel.isHidden(), true);
  await page.waitForFunction(() => document.activeElement?.id === "open-editor");
} finally {
  await browser.close();
}

console.log("settings/editor panel browser ok");
