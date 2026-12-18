import assert from "node:assert/strict";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.addInitScript(() => {
    const original = Worker.prototype.postMessage;
    globalThis.selectionCompilations = 0;
    Worker.prototype.postMessage = function(message, transfer) {
      if (message?.compileSourceCount !== undefined) globalThis.selectionCompilations += 1;
      return original.call(this, message, transfer);
    };
  });
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const source = "@SYSTEM_TITLE\nPRINTL selection-timer\nTINPUT 5000,7,1,\"expired\"\nPRINTFORML selected={RESULT}\nINPUT\nRETURN\n";
    const file = {
      kind: "file", name: "TEST.ERB",
      async getFile() { return new File([source], this.name, { lastModified: 1 }); },
    };
    const root = {
      kind: "directory", name: "selection-pause",
      async getFileHandle(path) {
        if (path === file.name) return file;
        throw new DOMException(path, "NotFoundError");
      },
      async getDirectoryHandle(path) { throw new DOMException(path, "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    };
    let first = true;
    globalThis.__selectionTest = { cancel: null, count: 0 };
    window.showDirectoryPicker = () => {
      if (first) { first = false; return Promise.resolve(root); }
      globalThis.__selectionTest.count += 1;
      return new Promise((_, reject) => {
        globalThis.__selectionTest.cancel = () => reject(new DOMException("Cancelled", "AbortError"));
      });
    };
  });
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  await page.locator("#toolbar-select").click();
  await page.locator("#select-folder").click();
  await page.waitForFunction(() => globalThis.__selectionTest.cancel !== null);
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  await page.waitForTimeout(5500);
  assert.doesNotMatch(await page.locator("#console").innerText(), /selected=|expired/);
  await page.evaluate(() => globalThis.__selectionTest.cancel());
  await page.waitForFunction(() => !document.querySelector("#command-input")?.disabled);
  await page.locator("#command-input").fill("9");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("selected=9"));
  assert.doesNotMatch(await page.locator("#console").innerText(), /selected=7|expired/);
  assert.equal(await page.locator("#command-input").isEnabled(), true);
  const compilations = await page.evaluate(() => globalThis.selectionCompilations);
  await page.evaluate(() => {
    const files = new Map([
      ["MAIN.ERB", "@SYSTEM_TITLE\nPRINTSL LOADTEXT(\"marker.txt\")\nINPUT\nRETURN\n"],
      ["marker.txt", "adopted-host"],
    ]);
    const file = name => ({
      kind: "file", name,
      async getFile() { return new File([files.get(name)], name, { lastModified: 1 }); },
    });
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "prepared-selection",
      async getFileHandle(name) {
        if (files.has(name)) return file(name);
        throw new DOMException(name, "NotFoundError");
      },
      async getDirectoryHandle(name) { throw new DOMException(name, "NotFoundError"); },
      async *entries() { for (const name of files.keys()) yield [name, file(name)]; },
    });
  });
  await page.locator("#toolbar-select").click();
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input"
    && document.querySelector("#console")?.textContent.includes("adopted-host"));
  assert.equal(await page.evaluate(() => globalThis.selectionCompilations), compilations + 1,
    "cold replacement must adopt its compiled runtime rather than compile again");
  const timerPage = await browser.newPage();
  await timerPage.goto(new URL("../brera.html", import.meta.url).href);
  await timerPage.evaluate(() => {
    const folder = (name, source) => {
      const file = { kind: "file", name: "MAIN.ERB", async getFile() { return new File([source], this.name, { lastModified: 1 }); } };
      return {
        kind: "directory", name,
        async getFileHandle(path) { if (path === file.name) return file; throw new DOMException(path, "NotFoundError"); },
        async getDirectoryHandle(path) { throw new DOMException(path, "NotFoundError"); },
        async *entries() { yield [file.name, file]; },
      };
    };
    const roots = [
      folder("timer-owner", "@SYSTEM_TITLE\nPRINTL timer-owner\nAWAIT 9999\nINPUT\nRETURN\n"),
      folder("timer-replacement", "@SYSTEM_TITLE\nPRINTL timer-replacement\nINPUT\nRETURN\n"),
    ];
    window.showDirectoryPicker = async () => roots.shift();
    const original = window.setTimeout;
    window.restoreSelectionTimer = () => { window.setTimeout = original; };
    window.setTimeout = function (handler, delay, ...args) {
      if (delay === 9999) window.selectionAwaitStarted = true;
      return original.call(this, handler, delay, ...args);
    };
  });
  await timerPage.locator("#select-folder").click();
  await timerPage.locator("#start-project").click();
  await timerPage.waitForFunction(() => window.selectionAwaitStarted === true);
  await timerPage.evaluate(() => window.restoreSelectionTimer());
  await timerPage.locator("#toolbar-select").click();
  await timerPage.locator("#select-folder").click();
  await timerPage.locator("#start-project").click();
  await timerPage.waitForFunction(() => document.querySelector("#console")?.textContent.includes("timer-replacement")
    && document.querySelector("#status")?.textContent === "Waiting input", null, { timeout: 5_000 });
  await timerPage.close();
} finally {
  await browser.close();
}
console.log("project selection pause browser ok");
