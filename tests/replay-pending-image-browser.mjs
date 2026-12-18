import assert from "node:assert/strict";
import { rm } from "node:fs/promises";
import { join } from "node:path";
import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-replay-pending-image-");
let browser;
try {
  browser = await launchChromium();
  const page = await browser.newPage({ viewport: { width: 1200, height: 900 } });
  await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
  await page.evaluate(async () => {
    const canvas = new OffscreenCanvas(2, 2);
    canvas.getContext("2d").fillRect(0, 0, 2, 2);
    const png = await canvas.convertToBlob({ type: "image/png" });
    let release;
    const gate = new Promise((resolve) => { release = resolve; });
    globalThis.releaseImage = release;
    globalThis.imageArmed = false;
    globalThis.imageBlocked = false;
    const source = '@SYSTEM_TITLE\nINPUT\nHTML_PRINT "<img src=\'slow\' width=\'20px\' height=\'20px\'>"\nTINPUT 30000,7\nINPUT\nRETURN\n';
    const file = (name, data, slow = false) => ({
      kind: "file", name,
      async getFile() {
        if (slow && globalThis.imageArmed && !globalThis.imageBlocked) {
          globalThis.imageBlocked = true;
          await gate;
        }
        return new File([data], name, { lastModified: 1 });
      },
    });
    const dir = (name, files) => ({
      kind: "directory", name,
      async getFileHandle(key) { const value = files.get(key); if (value?.kind === "file") return value; throw new DOMException("missing", "NotFoundError"); },
      async getDirectoryHandle(key) { const value = files.get(key); if (value?.kind === "directory") return value; throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield* files; },
    });
    const resources = dir("resources", new Map([
      ["images.csv", file("images.csv", "slow,slow.png\n")],
      ["slow.png", file("slow.png", png, true)],
    ]));
    window.showDirectoryPicker = async () => dir("fixture", new Map([
      ["MAIN.ERB", file("MAIN.ERB", source)], ["resources", resources],
    ]));
  });
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await page.locator("#close-editor").click();
  await page.evaluate(() => { globalThis.imageArmed = true; });
  await page.locator("#command-input").fill("1");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
  await page.waitForFunction(() => globalThis.imageBlocked);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  const downloading = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const path = join(directory, "pending-image.brera-replay");
  await (await downloading).saveAs(path);
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent === "Replay exported.");
  await page.locator("#editor-replay-file").setInputFiles(path);
  await assertReplayImport(page, undefined, 8000);
  assert.equal(await page.locator("#toolbar-select").isDisabled(), false);
  assert.equal(await page.evaluate(() => globalThis.imageBlocked), true);
  await page.evaluate(() => globalThis.releaseImage());
  await page.close();
} finally {
  try { await browser?.close(); }
  finally { await rm(directory, { recursive: true, force: true }); }
}
console.log("replay pending image browser ok");
