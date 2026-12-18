import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";

import { launchChromium } from "./lib/browser.mjs";

const html = await readFile(new URL("../brera.html", import.meta.url));
const source = `@SYSTEM_TITLE
PRINTL BEFORE
INPUT
TINPUT 1400,7,1,"deadline"
PRINTFORML timed={RESULT}
PRINTVL SAVETEXT("timed write","side.txt")
PRINTL WRITE_DONE
INPUT
RETURN
`;
const server = createServer((_request, response) => {
  response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  response.end(html);
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const url = `http://127.0.0.1:${server.address().port}/`;
const browser = await launchChromium();

const waitInput = page => page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
const waitNotice = (page, notice) => page.waitForFunction(notice => document.querySelector("#status")?.dataset.notice === notice, notice);
const sideFile = page => page.evaluate(async () => {
  try {
    const handle = await globalThis.quickTimedProject.getFileHandle("side.txt");
    return await (await handle.getFile()).text();
  } catch (error) {
    if (error.name === "NotFoundError") return null;
    throw error;
  }
});

try {
  for (const mode of ["fast", "held", "reject"]) {
    const hold = mode !== "fast";
    const page = await browser.newPage();
    try {
      await page.goto(url);
      await page.evaluate(async ({ source, hold, mode }) => {
        const root = await navigator.storage.getDirectory();
        const folder = await root.getDirectoryHandle("review-timed-write", { create: true });
        const writer = await (await folder.getFileHandle("MAIN.ERB", { create: true })).createWritable();
        await writer.write(source);
        await writer.close();
        globalThis.quickTimedProject = folder;
        globalThis.showDirectoryPicker = async () => folder;
        globalThis.reviewHoldQuickRead = hold;
        globalThis.rejectQuickRead = mode === "reject";
      }, { source, hold, mode });
      await page.locator("#select-folder").click();
      await page.locator("#start-project").click();
      await waitInput(page);
      await page.locator("#open-settings").click();
      await page.locator("#setting-quick-save-mode").selectOption("project");
      await page.locator("#setting-memory-only-writes").uncheck();
      await page.locator("#open-settings").click();
      await page.locator("#quick-save").click();
      await waitNotice(page, "Quick saved (project)");
      if (mode === "fast") {
        const before = page.locator("#console .console-line").filter({ hasText: "BEFORE" });
        await before.evaluate(line => { globalThis.savedConsoleRow = line; });
        await page.locator("#quick-load").click();
        await waitNotice(page, "Quick loaded");
        assert.equal(await before.evaluate(line => line === globalThis.savedConsoleRow), true);
      }
      await page.evaluate(() => {
        if (!globalThis.reviewHoldQuickRead) return;
        const original = FileSystemFileHandle.prototype.getFile;
        FileSystemFileHandle.prototype.getFile = async function(...args) {
          if (this.name === "brera_quick.brq") {
            await new Promise(resolve => { globalThis.reviewReleaseQuickRead = resolve; });
            FileSystemFileHandle.prototype.getFile = original;
            if (globalThis.rejectQuickRead) throw new Error("controlled read failure");
          }
          return original.apply(this, args);
        };
      });
      await page.locator("#command-input").fill("1");
      await page.locator("#input-line").evaluate(form => form.requestSubmit());
      await page.waitForFunction(() => Number(document.querySelector("#status")?.dataset.inputTimeoutMs) > 0);
      await page.locator("#quick-load").click();
      let whileRead = null;
      if (hold) {
        await page.waitForFunction(() => typeof globalThis.reviewReleaseQuickRead === "function");
        await page.waitForTimeout(2_000);
        whileRead = {
          console: await page.locator("#console").textContent(),
          file: await sideFile(page),
          inputDisabled: await page.locator("#command-input").isDisabled(),
        };
        assert.doesNotMatch(whileRead.console, /timed=7|WRITE_DONE/);
        assert.equal(whileRead.file, null);
        assert.equal(whileRead.inputDisabled, true);
        await page.evaluate(() => globalThis.reviewReleaseQuickRead());
      }
      if (mode === "reject") {
        await page.waitForFunction(() => document.querySelector("#status")?.textContent.includes("controlled read failure"));
        await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("WRITE_DONE"), null, { timeout: 6_000 });
        assert.equal(await sideFile(page), "timed write");
        console.log(JSON.stringify({ mode, whileRead, after: await page.locator("#console").textContent() }));
        continue;
      }
      await waitNotice(page, "Quick loaded");
      await waitInput(page);
      const after = {
        console: await page.locator("#console").textContent(),
        file: await sideFile(page),
        remaining: await page.locator("#status").getAttribute("data-input-timeout-ms"),
      };
      assert.doesNotMatch(after.console, /WRITE_DONE|timed=7/);
      assert.equal(after.file, null);
      assert.equal(Number(after.remaining), 0);
      console.log(JSON.stringify({ mode, whileRead, after }));
    } finally {
      await page.close();
    }
  }
  for (const kind of ["read", "write"]) {
    const page = await browser.newPage();
    try {
      await page.goto(url);
      await page.evaluate(async kind => {
        const storage = await navigator.storage.getDirectory();
        const folder = await storage.getDirectoryHandle(`quick-host-${kind}`, { create: true });
        const command = kind === "read" ? 'PRINTSL LOADTEXT("held.txt")' : 'SAVETEXT "saved", "held.txt"';
        const source = `@SYSTEM_TITLE\nINPUT\n${command}\nPRINTL AFTER_HOST\nINPUT\nRETURN\n`;
        for (const [name, text] of [["MAIN.ERB", source], ["held.txt", "data"]]) {
          const writer = await (await folder.getFileHandle(name, { create: true })).createWritable();
          await writer.write(text);
          await writer.close();
        }
        globalThis.showDirectoryPicker = async () => folder;
      }, kind);
      await page.locator("#select-folder").click();
      await page.locator("#start-project").click();
      await waitInput(page);
      await page.locator("#open-settings").click();
      await page.locator("#setting-quick-save-mode").selectOption("browser");
      await page.locator("#open-settings").click();
      await page.locator("#quick-save").click();
      await waitNotice(page, "Quick saved (browser)");
      await page.evaluate(kind => {
        const method = kind === "read" ? "getFile" : "createWritable";
        const original = FileSystemFileHandle.prototype[method];
        FileSystemFileHandle.prototype[method] = async function (...args) {
          if (this.name === "held.txt") {
            await new Promise(resolve => { globalThis.releaseHost = resolve; });
            FileSystemFileHandle.prototype[method] = original;
          }
          return original.apply(this, args);
        };
      }, kind);
      await page.locator("#command-input").fill("1");
      await page.locator("#input-line").evaluate(form => form.requestSubmit());
      await page.waitForFunction(() => typeof globalThis.releaseHost === "function");
      await page.locator("#quick-load").click();
      await page.waitForFunction(() => document.querySelector("#status")?.textContent.includes("host request is pending"));
      assert.equal(await page.locator("#quick-load").isDisabled(), false);
      assert.doesNotMatch(await page.locator("#console").textContent(), /AFTER_HOST/);
      await page.evaluate(() => globalThis.releaseHost());
      await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("AFTER_HOST"));
      await waitInput(page);
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
