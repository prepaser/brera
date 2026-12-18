import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-replay-graphics-");
let browser;
try {
  browser = await launchChromium();
  const page = await browser.newPage({ viewport: { width: 1200, height: 900 } });
  await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const source = '@SYSTEM_TITLE\nGCREATE 0,16,16\nGSETBRUSH 0,0x80FF0000\nCBGSETG 0,0,0,1\nINPUT\nGFILLRECTANGLE 0,0,0,16,16\nSETTEXTBOX "preset"\nPRINTVL GGETCOLOR(0,0,0)\nINPUTS\nGFILLRECTANGLE 0,0,0,16,16\nPRINTFORML after={GGETCOLOR(0,0,0)}\nRETURN\n';
    const file = { kind: "file", name: "TEST.ERB", async getFile() { return new File([source], this.name, { lastModified: 1 }); } };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "replay-graphics",
      async getFileHandle(name) { if (name === file.name) return file; throw new DOMException("missing", "NotFoundError"); },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    });
  });
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await page.locator("#close-editor").click();
  await page.locator("#command-input").fill("1");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "string");
  await page.waitForFunction(() => {
    const canvas = document.querySelector("#gfx-overlay");
    return canvas?.getContext("2d")?.getImageData(1, canvas.height - 2, 1, 1).data[3] === 128;
  });
  await page.locator("#command-input").fill("my draft");
  await page.locator("#command-input").evaluate((input) => input.setSelectionRange(1, 4));
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  const downloading = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const download = await downloading;
  const path = join(directory, "graphics.brera-replay");
  await download.saveAs(path);
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent === "Replay exported.");
  await page.locator("#editor-replay-file").setInputFiles(path);
  await assertReplayImport(page, /diverged/);
  await page.waitForFunction(() => {
    const canvas = document.querySelector("#gfx-overlay");
    return canvas?.getContext("2d")?.getImageData(1, canvas.height - 2, 1, 1).data[3] === 128;
  });
  assert.equal(await page.locator("#command-input").inputValue(), "my draft");
  assert.deepEqual(await page.locator("#command-input").evaluate((input) => [input.selectionStart, input.selectionEnd]), [1, 4]);
  await page.locator("#close-editor").click();
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
  assert.match(await page.locator("#console").innerText(), /after=3237937152/);
  await page.close();
} finally {
  try { await browser?.close(); }
  finally { await rm(directory, { recursive: true, force: true }); }
}
console.log("replay graphics rollback browser ok");
