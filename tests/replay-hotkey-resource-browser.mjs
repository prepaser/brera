import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { launchChromium } from "./lib/browser.mjs";

const html = await readFile("brera.html");
const server = createServer((_, response) => response.writeHead(200, { "content-type": "text/html" }).end(html));
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.evaluate(async () => {
    const storage = await navigator.storage.getDirectory();
    const project = await storage.getDirectoryHandle("hotkey-resource", { create: true });
    const resources = await project.getDirectoryHandle("resources", { create: true });
    const write = async (directory, name, text) => {
      const handle = await directory.getFileHandle(name, { create: true });
      const output = await handle.createWritable();
      await output.write(text);
      await output.close();
    };
    await write(project, "MAIN.ERB", '@SYSTEM_TITLE\nINPUT\nPRINTL ARMED\nINPUT\nPRINTVL SAVETEXT("blue","resources/a.txt")\nPRINTL WRITE_DONE\nINPUT\nRETURN\n');
    await write(project, "HOTKEY.ERB", "@HOTKEY(KEY)\nRETURN -1\n");
    await write(project, "emuera.config", "UseKeyMacro:YES\n");
    await write(resources, "a.txt", "red");
    await write(resources, "b.txt", "stable");
    globalThis.showDirectoryPicker = async () => project;
  });
  await page.locator("#open-settings").click();
  await page.locator("#setting-rolling-replay").check();
  await page.locator("#setting-memory-only-writes").check();
  await page.locator("#setting-hot-reload").uncheck();
  await page.locator("#open-settings").click();
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  const waitInput = (marker = "") => page.waitForFunction(marker =>
    document.querySelector("#status")?.dataset.inputKind === "integer" &&
    document.querySelector("#console")?.textContent.includes(marker), marker);
  const input = page.locator("#command-input");
  const advance = async (marker) => {
    await input.fill("1");
    await page.locator("#input-line").evaluate(form => form.requestSubmit());
    await waitInput(marker);
  };
  const exportRecent = async (expected = /^Exported \d+ recent steps/) => {
    await page.locator("#open-editor").click();
    await page.locator("#editor-tab-diagnostics-btn").click();
    const status = page.locator("#editor-replay-status");
    await status.evaluate(element => { element.textContent = ""; });
    await page.locator("#editor-replay-recent").click();
    await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent);
    assert.match(await status.textContent(), expected);
    await page.locator("#close-editor").click();
  };
  await waitInput();
  await input.blur();
  await page.keyboard.press("Control+d");
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hotkeys on");
  await advance("ARMED");
  await exportRecent();
  await page.evaluate(() => {
    const getFile = FileSystemFileHandle.prototype.getFile;
    FileSystemFileHandle.prototype.getFile = async function() {
      if (this.name === "b.txt") {
        await new Promise(resolve => { globalThis.releaseResourceRead = resolve; });
        FileSystemFileHandle.prototype.getFile = getFile;
      }
      return getFile.call(this);
    };
  });
  await advance("WRITE_DONE");
  await page.waitForFunction(() => typeof globalThis.releaseResourceRead === "function");
  const status = page.locator("#status");
  const generation = await status.getAttribute("data-input-generation");
  await input.fill("");
  await input.blur();
  await page.keyboard.press("a");
  await page.waitForFunction(() => document.querySelector("#command-input")?.value === "a");
  assert.equal(await status.getAttribute("data-input-generation"), generation);
  await page.evaluate(() => globalThis.releaseResourceRead());
  await exportRecent(/^Exported 0 recent steps/);
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
console.log("rolling replay unhandled hotkey browser ok");
