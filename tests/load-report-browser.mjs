import assert from "node:assert/strict";

import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();

async function waitForInput(page) {
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
}

async function readLoadReport(page) {
  return page.waitForFunction(() => {
    const text = document.querySelector("#load-report")?.textContent?.trim() ?? "";
    return /^Loaded(?: from cache)? \d+ sources .*functions.*instructions.*\d+ ms$/i.test(text) ? text : null;
  }).then((handle) => handle.jsonValue());
}

async function chooseAnotherProject(page, start = true) {
  if (await page.locator("#project-select").isHidden()) await page.locator("#toolbar-select").click();
  await page.locator("#select-folder").click();
  if (start) await page.locator("#start-project").click();
}

const firstSource = [
  "@SYSTEM_TITLE",
  "SIF LINECOUNT == 1",
  "CLEARLINE 1",
  'PRINTL "first-title"',
  "INPUT",
  'PRINTL "after-input"',
  "INPUT",
  "RETURN",
  "@OPTIONAL_BROKEN",
  "NOT_A_COMMAND",
  "RETURN",
  "",
].join("\n");
const replacementSource = [
  "@SYSTEM_TITLE",
  'PRINTL "second-title"',
  "INPUT",
  "RETURN",
  "",
].join("\n");
const helperSource = "@SECOND_HELPER\nRETURN\n";

try {
  const page = await browser.newPage({ viewport: { width: 360, height: 640 } });
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.evaluate(({ firstSource, replacementSource, helperSource }) => {
    let helperText = helperSource;
    let helperRevision = 1;
    globalThis.updateLoadReportHelper = () => {
      helperText = "@SECOND_HELPER\nPRINTL updated\nRETURN\n";
      helperRevision += 1;
    };
    const first = {
      kind: "directory",
      name: "load-report-first",
      async getFileHandle(path) {
        if (path === "MAIN.ERB") return {
          kind: "file",
          name: "MAIN.ERB",
          async getFile() { return new File([firstSource], this.name, { lastModified: 1 }); },
        };
        throw new DOMException(`${path} not found`, "NotFoundError");
      },
      async getDirectoryHandle(path) { throw new DOMException(`${path} not found`, "NotFoundError"); },
      async *entries() { yield ["MAIN.ERB", await this.getFileHandle("MAIN.ERB")]; },
    };
    const second = {
      kind: "directory",
      name: "load-report-second",
      async getFileHandle(path) {
        if (path === "MAIN.ERB") return {
          kind: "file",
          name: "MAIN.ERB",
          async getFile() { return new File([replacementSource], this.name, { lastModified: 1 }); },
        };
        if (path === "HELPER.ERB") return {
          kind: "file",
          name: "HELPER.ERB",
          async getFile() { return new File([helperText], this.name, { lastModified: helperRevision }); },
        };
        throw new DOMException(`${path} not found`, "NotFoundError");
      },
      async getDirectoryHandle(path) { throw new DOMException(`${path} not found`, "NotFoundError"); },
      async *entries() {
        yield ["MAIN.ERB", await this.getFileHandle("MAIN.ERB")];
        yield ["HELPER.ERB", await this.getFileHandle("HELPER.ERB")];
      },
    };
    const rejected = () => Promise.reject(new DOMException("cancelled", "AbortError"));
    const empty = {
      ...first,
      name: "load-report-empty",
      async getFileHandle(path) { throw new DOMException(`${path} not found`, "NotFoundError"); },
      async *entries() {},
    };
    const roots = [first, second, empty, rejected];
    window.showDirectoryPicker = async () => {
      const next = roots.shift();
      if (!next) throw new DOMException("cancelled", "AbortError");
      return typeof next === "function" ? next() : next;
    };
  }, { firstSource, replacementSource, helperSource });

  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForInput(page);
  const firstReport = await readLoadReport(page);
  assert.equal(await page.locator("#launch-timings").textContent(), "");
  assert.match(firstReport, /Loaded(?: from cache)? 1 sources /i);
  assert.match(firstReport, /1 skipped/i);
  const firstReportDetails = await page.locator("#load-report").getAttribute("title");
  assert.ok(firstReportDetails);
  assert.match(firstReportDetails, /OPTIONAL_BROKEN/);
  assert.match(firstReportDetails, /E_UNKNOWN_COMMAND/);
  assert.doesNotMatch(await page.locator("#status").textContent(), /E_CALL_SKIPPED/);
  assert.doesNotMatch(await page.locator("#console").innerText(), /Loaded .*sources?/i);
  assert.match(await page.locator("#console").innerText(), /first-title/);

  const reportBox = await page.locator("#load-report").boundingBox();
  const statusBox = await page.locator("#status").boundingBox();
  assert.ok(reportBox && statusBox, "toolbar load report and status must be rendered");
  assert.ok(reportBox.width <= 340, "load report must fit a narrow toolbar");
  assert.ok(reportBox.x + reportBox.width <= 360, "load report must not overflow the viewport");
  assert.ok(statusBox.x + statusBox.width <= 360, "status must not overflow the viewport");

  await page.locator("#command-input").fill("1");
  const home = page.locator("#toolbar-select");
  assert.equal(await home.textContent(), "Home");
  await home.click();
  assert.equal(await page.locator("#home-status").innerText(), "Select a project to start.");
  for (const selector of ["#status", "#load-report", "#input-line"]) {
    assert.equal(await page.locator(selector).isHidden(), true, selector);
  }
  assert.equal(await page.locator("#project-select").evaluate(el => el.getBoundingClientRect().bottom), page.viewportSize().height);
  await home.click();
  assert.equal(await page.locator("#load-report").innerText(), firstReport);
  assert.equal(await page.locator("#command-input").inputValue(), "1");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("after-input"));
  assert.equal(await page.locator("#load-report").isHidden(), true);
  assert.equal(await page.locator("#load-report").textContent(), "");
  assert.equal(await page.locator("#load-report").getAttribute("aria-label"), null);

  await page.locator("#open-settings").click();
  await page.locator("#setting-launch-timings").check();
  await page.locator("#open-settings").click();
  await chooseAnotherProject(page);
  await waitForInput(page);
  const replacementReport = await readLoadReport(page);
  await page.waitForFunction(() => document.querySelector("#launch-timings").textContent.includes("Rendered"));
  const timings = await page.locator("#launch-timings").textContent();
  assert.match(timings, /Worker send · \d+ B[\s\S]*Worker reply[\s\S]*First input/);
  assert.doesNotMatch(timings, /second-title|\.ERB|load-report-second/i);
  assert.notEqual(replacementReport, firstReport);
  assert.match(replacementReport, /Loaded(?: from cache)? 2 sources /i);
  assert.match(await page.locator("#console").innerText(), /second-title/);
  assert.doesNotMatch(await page.locator("#console").innerText(), /Loaded .*sources?/i);

  if (await page.locator("#hot-reload-toggle").textContent() === "Hot Reload: Off") {
    await page.locator("#hot-reload-toggle").click();
  }
  await page.evaluate(() => globalThis.updateLoadReportHelper());
  try {
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hot reload applied", null, { timeout: 10_000 });
  } catch (error) {
    const state = await page.evaluate(() => ({ status: document.querySelector("#status")?.textContent, toggle: document.querySelector("#hot-reload-toggle")?.textContent }));
    throw new Error(`Hot reload did not finish: ${JSON.stringify(state)}`, { cause: error });
  }
  assert.equal(await page.locator("#load-report").isHidden(), true);
  assert.equal(await page.locator("#load-report").textContent(), "");

  await chooseAnotherProject(page);
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "No ERB or ERH sources found");
  assert.equal(await page.locator("#load-report").isHidden(), true);
  assert.equal(await page.locator("#project-select").isVisible(), true);
  await page.locator("#toolbar-select").click();
  assert.match(await page.locator("#console").innerText(), /second-title/);

  await chooseAnotherProject(page, false);
  await page.waitForTimeout(250);
  assert.equal(await page.locator("#load-report").isHidden(), true);
  assert.match(await page.locator("#console").innerText(), /second-title/);
  await page.close();

  const running = await browser.newPage();
  await running.goto(new URL("../brera.html", import.meta.url).href);
  await running.evaluate(() => {
    const text = "@SYSTEM_TITLE\nPRINTL ready\nFOR LOCAL,0,2000000\nNEXT\nINPUT\nRETURN\n";
    const file = {
      kind: "file", name: "MAIN.ERB",
      async getFile() { return new File([text], this.name, { lastModified: 1 }); },
    };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "continuous-start",
      async getFileHandle(name) {
        if (name === "MAIN.ERB") return file;
        throw new DOMException("not found", "NotFoundError");
      },
      async getDirectoryHandle() { throw new DOMException("not found", "NotFoundError"); },
      async *entries() { yield ["MAIN.ERB", file]; },
    });
  });
  await running.locator("#select-folder").click();
  await running.locator("#start-project").click();
  await running.waitForFunction(() => document.querySelector("#console")?.textContent.includes("ready") && !document.querySelector("#load-report")?.hidden);
  assert.match(await running.locator("#load-report").textContent(), /Loaded(?: from cache)? 1 sources /i);
  await running.locator("#cancel-extension-selection").evaluate((element) => element.click());
  assert.equal(await running.locator("#load-report").isHidden(), true);
  await waitForInput(running);
  assert.equal(await running.locator("#load-report").isHidden(), true);
  await running.close();
} finally {
  await browser.close();
}

console.log("load report browser ok");
