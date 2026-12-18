import assert from "node:assert/strict";
import { readFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { gunzipSync, gzipSync } from "node:zlib";
import { decode, encode } from "@msgpack/msgpack";
import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-replay-primitive-");
let browser;
const viewport = { width: 720, height: 900 };

async function importReorderedOutcomes(page, recording) {
  for (const step of recording.steps) step.outcome = Object.fromEntries(Object.entries(step.outcome).reverse());
  await page.locator("#editor-replay-file").setInputFiles({
    name: "reordered.brera-replay",
    mimeType: "application/octet-stream",
    buffer: gzipSync(encode(recording, { useBigInt64: true })),
  });
  await assertReplayImport(page);
}

try {
  browser = await launchChromium();
  const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const source = "@SYSTEM_TITLE\nINPUT\nTWAIT 500, 1\nINPUTMOUSEKEY 15\nPRINTFORML {RESULT:0}|{RESULT:1}|{RESULT:2}\nRETURN\n";
    const file = {
      kind: "file", name: "TEST.ERB",
      async getFile() { return new File([source], this.name, { lastModified: 1 }); },
    };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "replay-primitive-buffer",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException("missing", "NotFoundError");
      },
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
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "enterKey");
  await page.evaluate(() => window.dispatchEvent(new KeyboardEvent("keydown", {
    key: "B", code: "KeyB", keyCode: 66, bubbles: true,
  })));
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
  assert.match(await page.locator("#console").innerText(), /3\|66\|66/);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  const downloading = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const download = await downloading;
  const replayPath = join(directory, "primitive.brera-replay");
  await download.saveAs(replayPath);
  const document = decode(gunzipSync(await readFile(replayPath)), { useBigInt64: true });
  assert.deepEqual(document.steps.map(step => step.input.type), ["value", "timeout", "primitive"]);
  assert.deepEqual(document.steps.map(step => step.kind), ["integer", "enterKey", "primitiveMouseKey"]);
  assert.equal(document.steps.at(-1).input.value.value, 66);
  assert.equal(document.steps.at(-1).outcome.type, "halt");
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent === "Replay exported.");
  await importReorderedOutcomes(page, document);
  await page.close();

  const macroPage = await browser.newPage({ viewport });
  await macroPage.goto(new URL("../brera.html", import.meta.url).href);
  await macroPage.evaluate(() => {
    const source = "@SYSTEM_TITLE\nINPUT\nPRINTVL RESULT\nINPUT\nPRINTVL RESULT\nINPUT\nPRINTVL RESULT\nINPUT\nPRINTVL RESULT\nRETURN\n";
    const file = {
      kind: "file", name: "MACRO.ERB",
      async getFile() { return new File([source], this.name, { lastModified: 1 }); },
    };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "replay-macro-values",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException("missing", "NotFoundError");
      },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    });
  });
  await macroPage.locator("#select-folder").click();
  await macroPage.locator("#start-project").click();
  await macroPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await macroPage.locator("#open-editor").click();
  await macroPage.locator("#editor-tab-diagnostics-btn").click();
  await macroPage.locator("#editor-replay-record").click();
  await macroPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await macroPage.locator("#close-editor").click();
  await macroPage.locator("#command-input").fill("1\\n2\\n3\\e");
  await macroPage.locator("#input-line").evaluate(form => form.requestSubmit());
  await macroPage.waitForFunction(() => {
    const input = document.querySelector("#command-input");
    return input && !input.disabled && document.querySelector("#console")?.innerText?.includes("3\n3");
  });
  await macroPage.locator("#command-input").fill("4");
  await macroPage.locator("#input-line").evaluate(form => form.requestSubmit());
  await macroPage.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
  assert.match(await macroPage.locator("#console").innerText(), /1\n1\n2\n2\n3\n3\n4\n4/);
  await macroPage.locator("#open-editor").click();
  await macroPage.locator("#editor-tab-diagnostics-btn").click();
  const macroDownloading = macroPage.waitForEvent("download");
  await macroPage.waitForFunction(() => {
    const button = document.querySelector("#editor-replay-export");
    return button instanceof HTMLButtonElement && !button.disabled;
  });
  await macroPage.locator("#editor-replay-export").click();
  const macroDownload = await macroDownloading;
  const macroReplayPath = join(directory, "macro-values.brera-replay");
  await macroDownload.saveAs(macroReplayPath);
  const macroDocument = decode(gunzipSync(await readFile(macroReplayPath)), { useBigInt64: true });
  assert.deepEqual(macroDocument.steps.map(step => step.input.type), ["value", "value", "value", "macroSkipClear", "value"]);
  assert.deepEqual(macroDocument.steps.filter(step => step.input.type === "value").map(step => step.input.value), ["1", "2", "3", "4"]);
  assert.equal(macroDocument.steps[2].input.messageSkip, true);
  await importReorderedOutcomes(macroPage, macroDocument);
  await macroPage.close();
} finally {
  try { await browser?.close(); }
  finally { await rm(directory, { recursive: true, force: true }); }
}
console.log("buffered primitive replay ok");
