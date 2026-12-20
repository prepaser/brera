import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { gzipSync, gunzipSync } from "node:zlib";
import { decode, encode } from "@msgpack/msgpack";

import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";

const browser = await launchChromium();
const colors = await Promise.all(["red", "blue"].map(async (name) =>
  [...await readFile(new URL(`./fixtures/replay-resources/${name}.avif`, import.meta.url))],
));

async function installProject(page, initialColor = 1, options = {}) {
  const source = options.source ?? "@SYSTEM_TITLE\nTINPUT 10000,7\nPRINTFORML result={RESULT}\nHTML_PRINT \"<img src='image' width='20px' height='20px'>\"\nINPUT\nPRINTL replay-ready\nINPUT\nPRINTSL GETTEXTBOX()\nPRINTSL GETLINESTR(\"-\")\nDRAWLINE\nCUSTOMDRAWLINE 界-\nPRINTL recording-step\nINPUT\nRETURN\n";
  const spriteCsv = options.spriteCsv ?? "image,image.avif\n";
  await page.evaluate(({ colors, initialColor, source, spriteCsv, replayText }) => {
    const file = {
      kind: "file", name: "TEST.ERB",
      async getFile() {
        return new File([source], this.name);
      },
    };
    window.assetByte = initialColor;
    window.replayText = replayText;
    const textFile = {
      kind: "file", name: "value.txt",
      async getFile() { return new File([window.replayText], this.name); },
    };
    const asset = {
      kind: "file", name: "image.avif",
      async getFile() {
        if (window.holdAssetRead) {
          window.assetReadStarted = true;
          await new Promise((resolve) => { window.finishAssetRead = resolve; });
        }
        return new File([Uint8Array.from(colors[window.assetByte - 1])], this.name);
      },
    };
    const csv = { kind: "file", name: "sprites.csv", async getFile() { return new File([spriteCsv], this.name); } };
    const extra = (name) => ({ kind: "file", name, async getFile() { return new File([Uint8Array.of(1)], name); } });
    const entries = new Map([[asset.name, asset], [csv.name, csv], ["z.png", extra("z.png")], ["\uac00.png", extra("\uac00.png")]]);
    const resources = {
      kind: "directory", name: "resources",
      async getFileHandle(name) {
        if (entries.has(name)) return entries.get(name);
        throw new DOMException("missing", "NotFoundError");
      },
      async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
      async *entries() { yield* entries; },
    };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "fixture",
      async getFileHandle(name) {
        if (name === file.name) return file;
        if (replayText !== undefined && name === textFile.name) return textFile;
        throw new DOMException("missing", "NotFoundError");
      },
      async getDirectoryHandle(name) {
        if (name === resources.name) return resources;
        throw new DOMException("missing", "NotFoundError");
      },
      async *entries() {
        yield [file.name, file];
        yield [resources.name, resources];
        if (replayText !== undefined) yield [textFile.name, textFile];
      },
    });
  }, { colors, initialColor, source, spriteCsv, replayText: options.replayText });
}

try {
  const context = await browser.newContext({ locale: "en-US", viewport: { width: 1280, height: 900 } });
  const page = await context.newPage();
  await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
  await installProject(page);
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.evaluate(() => {
    const input = document.querySelector("#editor-replay-file");
    const file = {
      name: "large.brera-replay", size: 256 * 1024 * 1024 + 1,
      arrayBuffer() { window.oversizedRead = true; return Promise.resolve(new ArrayBuffer(0)); },
    };
    Object.defineProperty(input, "files", { configurable: true, value: [file] });
    input.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("compressed bytes"));
  assert.equal(await page.evaluate(() => Boolean(window.oversizedRead)), false);

  await page.evaluate(() => {
    const input = document.querySelector("#editor-replay-file");
    const file = {
      name: "pending.brera-replay", size: 4,
      arrayBuffer() {
        window.replayReadStarted = true;
        return new Promise((resolve) => { window.finishReplayRead = () => resolve(new ArrayBuffer(4)); });
      },
    };
    Object.defineProperty(input, "files", { configurable: true, value: [file] });
    input.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await page.waitForFunction(() => window.replayReadStarted === true);
  assert.equal(await page.locator("#command-input").isDisabled(), false);
  assert.equal(await page.locator("#toolbar-select").isDisabled(), false);
  await page.locator("#close-editor").click();
  await page.locator("#open-editor").click();
  await page.waitForFunction(() => !document.querySelector("#editor-replay-import")?.disabled);
  await page.evaluate(() => window.finishReplayRead());
  await page.waitForTimeout(100);
  assert.doesNotMatch(await page.locator("#editor-replay-status").textContent(), /completed/i);

  await page.evaluate(() => {
    window.replayReadStarted = false;
    const input = document.querySelector("#editor-replay-file");
    const file = {
      name: "pending-input.brera-replay", size: 4,
      arrayBuffer() {
        window.replayReadStarted = true;
        return new Promise((resolve) => { window.finishReplayRead = () => resolve(new ArrayBuffer(4)); });
      },
    };
    Object.defineProperty(input, "files", { configurable: true, value: [file] });
    input.dispatchEvent(new Event("change", { bubbles: true }));
  });
  await page.waitForFunction(() => window.replayReadStarted === true);
  await page.locator("#command-input").fill("3");
  await page.locator("#command-input").press("Enter");
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("result=3"));
  await page.waitForFunction(() => document.querySelector(".console-image img")?.naturalWidth > 0);
  await page.waitForFunction(() => /cancelled/i.test(document.querySelector("#editor-replay-status")?.textContent ?? ""));
  await page.evaluate(() => window.finishReplayRead());
  await page.waitForTimeout(100);
  assert.doesNotMatch(await page.locator("#editor-replay-status").textContent(), /completed/i);

  await page.evaluate(() => { window.assetByte = 2; });
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("resources changed"));
  await page.evaluate(() => { window.assetByte = 1; });
  await page.evaluate(() => { window.holdAssetRead = true; window.assetReadStarted = false; });
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => window.assetReadStarted === true);
  assert.equal(await page.locator("#command-input").isDisabled(), false);
  await page.locator("#command-input").fill("4");
  await page.locator("#command-input").press("Enter");
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("replay-ready"));
  await page.waitForFunction(() => /cancelled/i.test(document.querySelector("#editor-replay-status")?.textContent ?? ""));
  await page.evaluate(() => { window.holdAssetRead = false; window.finishAssetRead(); });
  await page.waitForFunction(() => !document.querySelector("#editor-replay-record")?.disabled);
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
  await page.locator("#close-editor").click();
  await page.setViewportSize({ width: 1440, height: 900 });
  const recordedWidth = await page.locator("#console").evaluate((el) => el.clientWidth);
  await page.locator("#command-input").fill("6");
  await page.locator("#command-input").press("Enter");
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("recording-step"));
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "4");
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.setViewportSize({ width: 1000, height: 900 });
  await page.waitForFunction(width => document.querySelector("#console").clientWidth < width, recordedWidth);
  await page.evaluate(() => { delete document.querySelector("#editor-replay-file").files; });
  const downloading = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const path = await (await downloading).path();
  await page.evaluate(() => { window.assetByte = 2; });
  await page.locator("#editor-replay-file").setInputFiles(path);
  await assertReplayImport(page, /resources changed/);
  await page.evaluate(() => { window.assetByte = 1; });
  await page.locator("#editor-replay-file").setInputFiles([]);
  await page.locator("#command-input").fill("unsent");
  await page.locator("#editor-replay-file").setInputFiles(path);
  await assertReplayImport(page);

  const replayBytes = [...await readFile(path)];
  const missingLine = decode(gunzipSync(Buffer.from(replayBytes)), { useBigInt64: true });
  const lineStep = missingLine.steps.find((step) => step.hostResponses.some(({ kind }) => kind === "lineString"));
  assert.ok(lineStep, "recorded GETLINESTR response");
  lineStep.hostResponses = lineStep.hostResponses.filter(({ kind }) => kind !== "lineString");
  await page.locator("#editor-replay-file").setInputFiles([]);
  await page.locator("#editor-replay-file").setInputFiles({
    name: "missing-line.brera-replay", mimeType: "application/octet-stream",
    buffer: gzipSync(encode(missingLine, { useBigInt64: true })),
  });
  await assertReplayImport(page, /differs|diverged/i);

  const changedOutcome = decode(gunzipSync(Buffer.from(replayBytes)), { useBigInt64: true });
  assert.equal(changedOutcome.steps[0].outcome.type, "needInput");
  changedOutcome.steps[0].outcome.kind = "enterKey";
  await page.locator("#editor-replay-file").setInputFiles({
    name: "changed-outcome.brera-replay", mimeType: "application/octet-stream",
    buffer: gzipSync(encode(changedOutcome, { useBigInt64: true })),
  });
  await assertReplayImport(page, /outcome differs/);

  await page.evaluate((bytes) => {
    const input = document.querySelector("#editor-replay-file");
    const file = {
      name: "delayed.brera-replay", size: bytes.length,
      arrayBuffer() {
        window.delayedReplayStarted = true;
        return new Promise((resolve) => { window.finishDelayedReplay = () => resolve(Uint8Array.from(bytes).buffer); });
      },
    };
    Object.defineProperty(input, "files", { configurable: true, value: [file] });
    input.dispatchEvent(new Event("change", { bubbles: true }));
  }, replayBytes);
  await page.waitForFunction(() => window.delayedReplayStarted === true);
  await page.locator("#command-input").fill("5");
  await page.locator("#command-input").press("Enter");
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === undefined);
  await page.waitForFunction(() => /cancelled/i.test(document.querySelector("#editor-replay-status")?.textContent ?? ""));
  await page.evaluate(() => window.finishDelayedReplay());
  await page.waitForTimeout(100);
  assert.doesNotMatch(await page.locator("#editor-replay-status").textContent(), /completed/i);
  assert.match(await page.locator("#console").textContent(), /replay-ready/);
  await context.close();

  for (const [color, expected] of [[1, "Replay completed without divergence."], [2, "replay project fingerprint does not match. Use the original project, settings, extensions and resources."]]) {
    const otherContext = await browser.newContext({ locale: "ko-KR", viewport: { width: 1280, height: 900 } });
    try {
      const other = await otherContext.newPage();
      await other.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
      await installProject(other, color);
      await other.locator("#select-folder").click();
      await other.locator("#start-project").click();
      await other.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
      await other.locator("#open-editor").click();
      await other.locator("#editor-tab-diagnostics-btn").click();
      await other.locator("#editor-replay-file").setInputFiles({
        name: "recording.brera-replay", mimeType: "application/octet-stream", buffer: Buffer.from(replayBytes),
      });
      await assertReplayImport(other, expected);
      if (color === 1) await other.waitForFunction(() => document.querySelector(".console-image img")?.naturalWidth > 0);
    } finally {
      await otherContext.close();
    }
  }

  const maskedContext = await browser.newContext();
  try {
    const maskedPage = await maskedContext.newPage();
    await maskedPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await maskedPage.evaluate(() => {
      window.assetBytes = [0xef, 0xbb, 0xbf, 114, 101, 100];
      window.otherBytes = [1];
      window.resourceReads = { asset: 0, other: 0 };
      const file = (name, read) => ({ kind: "file", name, async getFile() { return new File([read()], name, { lastModified: 1 }); } });
      const program = file("MAIN.ERB", () => '@SYSTEM_TITLE\nINPUT\nSAVETEXT "blue", "resources/a.txt"\nPRINTL overlay-ready\nINPUT\nPRINTL replay-advanced\nINPUT\nRETURN\n');
      const asset = file("a.txt", () => { window.resourceReads.asset += 1; return Uint8Array.from(window.assetBytes); });
      const other = file("other.txt", () => { window.resourceReads.other += 1; return Uint8Array.from(window.otherBytes); });
      const resources = {
        kind: "directory", name: "resources",
        async getFileHandle(name) {
          if (name === "a.txt") return asset;
          if (name === "other.txt") return other;
          throw new DOMException("missing", "NotFoundError");
        },
        async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
        async *entries() { yield ["a.txt", asset]; yield ["other.txt", other]; },
      };
      window.showDirectoryPicker = async () => ({
        kind: "directory", name: "fixture",
        async getFileHandle(name) { if (name === "MAIN.ERB") return program; throw new DOMException("missing", "NotFoundError"); },
        async getDirectoryHandle(name) { if (name === "resources") return resources; throw new DOMException("missing", "NotFoundError"); },
        async *entries() { yield ["MAIN.ERB", program]; yield ["resources", resources]; },
      });
    });
    await maskedPage.locator("#select-folder").click();
    await maskedPage.locator("#start-project").click();
    await maskedPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
    await maskedPage.evaluate(() => {
      const memory = document.querySelector("#setting-memory-only-writes");
      memory.checked = true;
      memory.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await maskedPage.locator("#command-input").fill("1");
    await maskedPage.locator("#command-input").press("Enter");
    await maskedPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
    await maskedPage.locator("#open-editor").click();
    await maskedPage.locator("#editor-tab-diagnostics-btn").click();
    await maskedPage.evaluate(() => { window.resourceReads = { asset: 0, other: 0 }; });
    await maskedPage.locator("#editor-replay-record").click();
    await maskedPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    assert.deepEqual(await maskedPage.evaluate(() => window.resourceReads), { asset: 0, other: 1 });
    await maskedPage.locator("#close-editor").click();
    await maskedPage.locator("#command-input").fill("1");
    await maskedPage.locator("#command-input").press("Enter");
    await maskedPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "3");
    await maskedPage.locator("#open-settings").click();
    await maskedPage.locator("#setting-hot-reload-poll").fill("1");
    await maskedPage.locator("#setting-local-resource-poll").fill("1");
    await maskedPage.locator("#setting-hot-reload").check();
    await maskedPage.locator("#open-settings").click();
    await maskedPage.evaluate(() => { window.assetBytes = [0xef, 0xbb, 0xbf, 98, 108, 117, 101]; });
    await maskedPage.waitForFunction(() => document.querySelector("#status")?.textContent === "Resources reloaded");
    await maskedPage.locator("#open-settings").click();
    await maskedPage.locator("#setting-hot-reload").uncheck();
    await maskedPage.locator("#open-settings").click();
    await maskedPage.locator("#open-editor").click();
    await maskedPage.locator("#editor-tab-diagnostics-btn").click();
    const maskedDownload = maskedPage.waitForEvent("download");
    await maskedPage.locator("#editor-replay-export").click();
    const maskedPath = await (await maskedDownload).path();
    await maskedPage.locator("#editor-replay-file").setInputFiles(maskedPath);
    await assertReplayImport(maskedPage);
    await maskedPage.evaluate(() => { window.otherBytes = [2]; });
    await maskedPage.locator("#editor-replay-file").setInputFiles([]);
    await maskedPage.locator("#editor-replay-file").setInputFiles(maskedPath);
    await assertReplayImport(maskedPage, /resources changed/);
  } finally {
    await maskedContext.close();
  }

  const setupContext = await browser.newContext();
  try {
    const setupPage = await setupContext.newPage();
    const pageErrors = [];
    setupPage.on("pageerror", (error) => pageErrors.push(error.message));
    await setupPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(setupPage, 1, {
      source: "@SYSTEM_TITLE\nSETANIMETIMER 10\nSETBGIMAGE image,5,128\nHTML_PRINT \"<img src='anim' width='20px' height='20px'>\"\nINPUT\nPRINTL replay-step\nINPUT\nRETURN\n",
      spriteCsv: "image,image.avif\nanim,ANIME,1,1\nanim,image.avif,0,0,1,1,0,0,100\nanim,image.avif,0,0,1,1,0,0,100\n",
    });
    await setupPage.locator("#select-folder").click();
    await setupPage.locator("#start-project").click();
    await setupPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
    await setupPage.waitForFunction(() => document.querySelector(".console-image img")?.naturalWidth > 0);
    await setupPage.locator("#open-editor").click();
    await setupPage.locator("#editor-tab-diagnostics-btn").click();
    await setupPage.locator("#editor-replay-record").click();
    await setupPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await setupPage.locator("#close-editor").click();
    await setupPage.locator("#command-input").fill("1");
    await setupPage.locator("#command-input").press("Enter");
    await setupPage.waitForFunction(() => document.querySelector("#console")?.textContent.includes("replay-step"));
    await setupPage.locator("#open-editor").click();
    await setupPage.locator("#editor-tab-diagnostics-btn").click();
    await setupPage.evaluate(() => {
      window.originalReplayCompression = globalThis.CompressionStream;
      globalThis.CompressionStream = function () {
        return new TransformStream({ transform() { throw new Error("injected export failure"); } });
      };
    });
    await setupPage.locator("#editor-replay-export").click();
    await setupPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("injected export failure"));
    assert.equal(await setupPage.locator("#editor-replay-export").isEnabled(), true);
    await setupPage.evaluate(() => {
      globalThis.CompressionStream = function () {
        return new TransformStream({ transform(chunk, controller) {
          window.exportBlocked = true;
          return new Promise((resolve) => { window.releaseExport = () => { try { controller.enqueue(chunk); } catch {} resolve(); }; });
        } });
      };
    });
    await setupPage.locator("#editor-replay-export").click();
    await setupPage.waitForFunction(() => window.exportBlocked === true);
    assert.equal(await setupPage.locator("#command-input").isDisabled(), true);
    await setupPage.locator("#close-editor").click();
    await setupPage.waitForFunction(() => !document.querySelector("#command-input")?.disabled, null, { timeout: 5000 });
    await setupPage.evaluate(() => { window.releaseExport(); globalThis.CompressionStream = window.originalReplayCompression; });
    await setupPage.locator("#open-editor").click();
    await setupPage.locator("#editor-tab-diagnostics-btn").click();
    await setupPage.waitForFunction(() => !document.querySelector("#editor-replay-export")?.disabled);
    const download = setupPage.waitForEvent("download");
    await setupPage.locator("#editor-replay-export").click();
    const path = await (await download).path();
    const originalUrl = await setupPage.evaluate(() => {
      const url = document.querySelector(".console-image img").src;
      const original = globalThis.createImageBitmap;
      window.originalReplayBitmap = original;
      globalThis.createImageBitmap = (...args) => args[0] instanceof ImageBitmap
        ? Promise.reject(new Error("injected background snapshot failure")) : original(...args);
      return url;
    });
    await setupPage.locator("#editor-replay-file").setInputFiles(path);
    await setupPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("injected background snapshot failure"));
    await setupPage.waitForTimeout(300);
    assert.equal(await setupPage.evaluate((url) => fetch(url).then((response) => response.ok).catch(() => false), originalUrl), true);
    assert.equal(await setupPage.locator(".console-image img").evaluate((image) => image.naturalWidth), 1);
    await setupPage.waitForFunction(() => !document.querySelector("#editor-replay-import")?.disabled);
    await setupPage.evaluate(() => {
      globalThis.createImageBitmap = (...args) => args[0] instanceof ImageBitmap
        ? new Promise((resolve) => { window.releaseReplayBitmap = () => window.originalReplayBitmap(...args).then(resolve); })
        : window.originalReplayBitmap(...args);
    });
    await setupPage.locator("#editor-replay-file").setInputFiles([]);
    await setupPage.locator("#editor-replay-file").setInputFiles(path);
    await setupPage.waitForFunction(() => typeof window.releaseReplayBitmap === "function");
    await setupPage.locator("#close-editor").click();
    await setupPage.waitForFunction(() => !document.querySelector("#command-input")?.disabled, null, { timeout: 5000 });
    assert.equal(await setupPage.evaluate((url) => fetch(url).then((response) => response.ok).catch(() => false), originalUrl), true);
    await setupPage.evaluate(() => window.releaseReplayBitmap());
    await setupPage.waitForTimeout(150);
    assert.equal(await setupPage.locator(".console-image img").evaluate((image) => image.naturalWidth), 1);
    assert.deepEqual(pageErrors, []);
  } finally {
    await setupContext.close();
  }

  const promptContext = await browser.newContext();
  try {
    const promptPage = await promptContext.newPage();
    await promptPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(promptPage, 1, { source: '@SYSTEM_TITLE\nLOCAL = MOVETEXTBOX(10,5,200)\nSETTEXTBOX "preset"\nTINPUT 3000,7\nPRINTFORML timeout=%GETTEXTBOX()%\nINPUTS\nRETURN\n' });
    await promptPage.locator("#select-folder").click();
    await promptPage.locator("#start-project").click();
    await promptPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "1");
    await promptPage.locator("#open-editor").click();
    await promptPage.locator("#editor-tab-diagnostics-btn").click();
    await promptPage.locator("#editor-replay-record").click();
    await promptPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await promptPage.locator("#command-input").fill("typed");
    await promptPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2", null, { timeout: 8000 });
    const promptDownload = promptPage.waitForEvent("download");
    await promptPage.locator("#editor-replay-export").click();
    const promptPath = await (await promptDownload).path();
    await promptPage.locator("#command-input").fill("different");
    await promptPage.locator("#editor-replay-file").setInputFiles(promptPath);
    await assertReplayImport(promptPage, undefined, 10000);
    assert.equal(await promptPage.locator("#command-input").inputValue(), "typed");
    assert.match(await promptPage.locator("#console").innerText(), /timeout=typed/);
  } finally {
    await promptContext.close();
  }

  const timerContext = await browser.newContext();
  try {
    const timerPage = await timerContext.newPage();
    await timerPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(timerPage, 1, { source: '@SYSTEM_TITLE\nPRINTBUTTON "choose",1\nTINPUT 1800,7\nPRINTFORML result={RESULT}\nINPUT\nRETURN\n' });
    await timerPage.locator("#select-folder").click();
    await timerPage.locator("#start-project").click();
    await timerPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "1");
    assert.equal(await timerPage.locator("button.console-choice").isEnabled(), true);
    await timerPage.locator("#open-editor").click();
    await timerPage.locator("#editor-tab-diagnostics-btn").click();
    await timerPage.locator("#editor-replay-record").click();
    await timerPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await timerPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2", null, { timeout: 8000 });
    const download = timerPage.waitForEvent("download");
    await timerPage.locator("#editor-replay-export").click();
    const path = await (await download).path();
    await timerPage.evaluate(() => {
      const postMessage = Worker.prototype.postMessage;
      window.delayedReplayDebug = false;
      Worker.prototype.postMessage = function (message, ...rest) {
        if (!window.delayedReplayDebug && message?.packet instanceof ArrayBuffer &&
          new TextDecoder().decode(new Uint8Array(message.packet)).includes("debugConfigure")) {
          window.delayedReplayDebug = true;
          const worker = this;
          setTimeout(() => { window.delayedReplayDebugFinished = true; postMessage.call(worker, message, ...rest); }, 2400);
          return;
        }
        return postMessage.call(this, message, ...rest);
      };
    });
    await timerPage.locator("#editor-replay-file").setInputFiles(path);
    await timerPage.waitForFunction(() => window.delayedReplayDebug === true);
    await timerPage.waitForFunction(() => window.delayedReplayDebugFinished &&
      Boolean(document.querySelector("#status")?.dataset.inputTimeoutMs) &&
      document.querySelector("button.console-choice")?.disabled === true, null, { timeout: 8000 });
    await assertReplayImport(timerPage, undefined, 10000);
  } finally {
    await timerContext.close();
  }

  const cancelContext = await browser.newContext();
  try {
    const cancelPage = await cancelContext.newPage();
    await cancelPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await cancelPage.evaluate(() => {
      const main = { kind: "file", name: "MAIN.ERB", async getFile() { return new File(['@SYSTEM_TITLE\nINPUT\nPRINTSL LOADTEXT("slow.txt")\nINPUT\nRETURN\n'], this.name); } };
      const slow = { kind: "file", name: "slow.txt", async getFile() {
        if (window.blockReplayRead) await new Promise((resolve) => { window.releaseReplayRead = resolve; });
        return new File(["known text"], this.name);
      } };
      const files = new Map([[main.name, main], [slow.name, slow]]);
      window.showDirectoryPicker = async () => ({
        kind: "directory", name: "cancel-test",
        async getFileHandle(name) { if (files.has(name)) return files.get(name); throw new DOMException("missing", "NotFoundError"); },
        async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
        async *entries() { yield* files; },
      });
    });
    await cancelPage.locator("#select-folder").click();
    await cancelPage.locator("#start-project").click();
    await cancelPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "1");
    await cancelPage.locator("#open-editor").click();
    await cancelPage.locator("#editor-tab-diagnostics-btn").click();
    await cancelPage.locator("#editor-replay-record").click();
    await cancelPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await cancelPage.locator("#close-editor").click();
    await cancelPage.locator("#command-input").fill("1");
    await cancelPage.locator("#command-input").press("Enter");
    await cancelPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
    const before = await cancelPage.locator("#console").innerText();
    await cancelPage.locator("#open-editor").click();
    await cancelPage.locator("#editor-tab-diagnostics-btn").click();
    const download = cancelPage.waitForEvent("download");
    await cancelPage.locator("#editor-replay-export").click();
    const path = await (await download).path();
    await cancelPage.evaluate(() => { window.blockReplayRead = true; });
    await cancelPage.locator("#editor-replay-file").setInputFiles(path);
    await cancelPage.waitForFunction(() => typeof window.releaseReplayRead === "function");
    await cancelPage.locator("#close-editor").click();
    await cancelPage.waitForFunction(() => !document.querySelector("#command-input")?.disabled, null, { timeout: 5000 });
    assert.equal(await cancelPage.locator("#console").innerText(), before);
    await cancelPage.evaluate(() => window.releaseReplayRead());
    await cancelPage.waitForTimeout(100);
    assert.equal(await cancelPage.locator("#console").innerText(), before);
  } finally {
    await cancelContext.close();
  }
  const prefixContext = await browser.newContext();
  try {
    const prefixPage = await prefixContext.newPage();
    await prefixPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(prefixPage, 1, { source: "@SYSTEM_TITLE\nINPUT\nPRINTL step1\nINPUT\nPRINTL step2\nINPUT\nPRINTL step3\nINPUT\nRETURN\n" });
    await prefixPage.locator("#select-folder").click();
    await prefixPage.locator("#start-project").click();
    await prefixPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
    await prefixPage.locator("#open-editor").click();
    await prefixPage.locator("#editor-tab-diagnostics-btn").click();
    await prefixPage.locator("#editor-replay-record").click();
    await prefixPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await prefixPage.locator("#close-editor").click();
    await prefixPage.locator("#command-input").fill("1");
    await prefixPage.locator("#command-input").press("Enter");
    await prefixPage.waitForFunction(() => document.querySelector("#console")?.textContent.includes("step1"));
    await prefixPage.evaluate((errorPacket) => {
      const original = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, ...args) {
        if (window.rejectReplaySnapshot && message.packet instanceof ArrayBuffer &&
          new TextDecoder().decode(new Uint8Array(message.packet)).includes("snapshot")) {
          window.rejectReplaySnapshot = false;
          const packet = Uint8Array.from(errorPacket).buffer;
          queueMicrotask(() => this.dispatchEvent(new MessageEvent("message", { data: { id: message.id, packet } })));
          return;
        }
        return original.call(this, message, ...args);
      };
      window.rejectReplaySnapshot = true;
    }, [...encode({ type: "error", message: "snapshot budget" })]);
    await prefixPage.locator("#command-input").fill("2");
    await prefixPage.locator("#command-input").press("Enter");
    await prefixPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("snapshot budget"));
    assert.equal(await prefixPage.locator("#command-input").isEnabled(), true);
    await prefixPage.locator("#command-input").fill("3");
    await prefixPage.locator("#command-input").press("Enter");
    await prefixPage.waitForFunction(() => document.querySelector("#console")?.textContent.includes("step3"));
    await prefixPage.locator("#open-editor").click();
    await prefixPage.locator("#editor-tab-diagnostics-btn").click();
    const download = prefixPage.waitForEvent("download");
    await prefixPage.locator("#editor-replay-export").click();
    const prefixPath = await (await download).path();
    await prefixPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("last completed step"));
    const prefix = decode(gunzipSync(await readFile(prefixPath)), { useBigInt64: true });
    assert.equal(prefix.steps.length, 1);
  } finally {
    await prefixContext.close();
  }

  for (const phase of ["start", "export"]) {
    const boundaryContext = await browser.newContext();
    try {
      const boundaryPage = await boundaryContext.newPage();
      await boundaryPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
      const source = phase === "start"
        ? "@SYSTEM_TITLE\nTINPUT 2500,7\nPRINTFORML result={RESULT}\nINPUT\nRETURN\n"
        : "@SYSTEM_TITLE\nINPUT\nPRINTL step1\nTINPUT 2500,7\nPRINTFORML result={RESULT}\nINPUT\nRETURN\n";
      await installProject(boundaryPage, 1, { source });
      await boundaryPage.locator("#select-folder").click();
      await boundaryPage.locator("#start-project").click();
      await boundaryPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "1");
      if (phase === "export") {
        await boundaryPage.locator("#open-editor").click();
        await boundaryPage.locator("#editor-tab-diagnostics-btn").click();
        await boundaryPage.locator("#editor-replay-record").click();
        await boundaryPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
        await boundaryPage.locator("#close-editor").click();
      }
      await boundaryPage.evaluate(() => {
        const original = Worker.prototype.postMessage;
        window.holdReplaySnapshot = true;
        Worker.prototype.postMessage = function (message, ...args) {
          if (window.holdReplaySnapshot && message.packet instanceof ArrayBuffer &&
            new TextDecoder().decode(new Uint8Array(message.packet)).includes("snapshot")) {
            window.holdReplaySnapshot = false;
            window.releaseReplaySnapshot = () => original.call(this, message, ...args);
            return;
          }
          return original.call(this, message, ...args);
        };
      });
      if (phase === "export") {
        await boundaryPage.locator("#command-input").fill("1");
        await boundaryPage.locator("#command-input").press("Enter");
        await boundaryPage.waitForFunction(() => typeof window.releaseReplaySnapshot === "function");
        await boundaryPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
      }
      await boundaryPage.locator("#open-editor").click();
      await boundaryPage.locator("#editor-tab-diagnostics-btn").click();
      await boundaryPage.locator(phase === "start" ? "#editor-replay-record" : "#editor-replay-export").click();
      if (phase === "start") await boundaryPage.waitForFunction(() => typeof window.releaseReplaySnapshot === "function");
      else await boundaryPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("Finalizing"));
      await boundaryPage.locator("#close-editor").click();
      await boundaryPage.waitForFunction(() => !document.querySelector("#command-input")?.disabled, null, { timeout: 5000 });
      await boundaryPage.waitForFunction(() => document.querySelector("#console")?.textContent.includes("result=7"), null, { timeout: 6000 });
      await boundaryPage.evaluate(() => window.releaseReplaySnapshot());
      await boundaryPage.waitForTimeout(100);
      await boundaryPage.locator("#open-editor").click();
      assert.equal(await boundaryPage.locator("#editor-replay-record").isEnabled(), phase === "start");
      assert.equal(await boundaryPage.locator("#editor-replay-export").isEnabled(), phase === "export");
      if (phase === "export") {
        assert.match(await boundaryPage.locator("#editor-replay-status").textContent(), /Earlier completed steps can still be exported/);
      }
    } finally {
      await boundaryContext.close();
    }
  }

  const rollingCancelContext = await browser.newContext();
  try {
    const page = await rollingCancelContext.newPage();
    await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(page, 1, { source: "@SYSTEM_TITLE\nINPUT\nINPUT\nINPUT\nINPUT\nINPUT\nRETURN\n" });
    await page.locator("#select-folder").click();
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "1");
    await page.locator("#open-editor").click();
    await page.locator("#editor-tab-diagnostics-btn").click();
    await page.locator("#editor-replay-record").click();
    await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await page.locator("#close-editor").click();
    await page.locator("#command-input").fill("1");
    await page.locator("#command-input").press("Enter");
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
    await page.evaluate(() => {
      const original = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, ...args) {
        if (window.observeRollingSnapshot && message.packet instanceof ArrayBuffer &&
          new TextDecoder().decode(new Uint8Array(message.packet)).includes("snapshot")) {
          window.observeRollingSnapshot = false;
          this.addEventListener("message", function onSnapshot(event) {
            if (event.data?.id !== message.id) return;
            this.removeEventListener("message", onSnapshot);
            window.rollingSnapshotReady = true;
          });
        }
        if (window.holdReplaySnapshot && message.packet instanceof ArrayBuffer &&
          new TextDecoder().decode(new Uint8Array(message.packet)).includes("snapshot")) {
          window.holdReplaySnapshot = false;
          window.releaseReplaySnapshot = () => original.call(this, message, ...args);
          return;
        }
        return original.call(this, message, ...args);
      };
      window.holdReplaySnapshot = true;
    });
    await page.locator("#command-input").fill("2");
    await page.locator("#command-input").press("Enter");
    await page.waitForFunction(() => typeof window.releaseReplaySnapshot === "function");
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "3");
    await page.locator("#open-editor").click();
    await page.locator("#editor-tab-diagnostics-btn").click();
    await page.locator("#editor-replay-export").click();
    await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("Finalizing"));
    await page.locator("#close-editor").click();
    await page.waitForFunction(() => !document.querySelector("#command-input")?.disabled);
    await page.evaluate(() => { window.releaseReplaySnapshot(); window.releaseReplaySnapshot = null; });
    await page.evaluate(() => { window.observeRollingSnapshot = true; });
    await page.locator("#open-settings").click();
    await page.locator("#setting-rolling-replay").check();
    await page.locator("#open-settings").click();
    await page.waitForFunction(() => window.rollingSnapshotReady);
    await page.evaluate(() => { window.holdReplaySnapshot = true; });
    await page.locator("#command-input").fill("3");
    await page.locator("#command-input").press("Enter");
    await page.waitForFunction(() => typeof window.releaseReplaySnapshot === "function");
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "4");
    await page.locator("#open-editor").click();
    await page.locator("#editor-tab-diagnostics-btn").click();
    await page.evaluate(() => {
      document.querySelector("#editor-replay-export").click();
      document.querySelector("#close-editor").click();
    });
    await page.waitForFunction(() => !document.querySelector("#command-input")?.disabled);
    await page.locator("#command-input").fill("4");
    await page.locator("#command-input").press("Enter");
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "5", null, { timeout: 3000 });
    await page.evaluate(() => window.releaseReplaySnapshot());
    await page.locator("#open-editor").click();
    const download = page.waitForEvent("download");
    await page.locator("#editor-replay-export").click();
    const path = await (await download).path();
    assert.equal(decode(gunzipSync(await readFile(path)), { useBigInt64: true }).steps.length, 1);
  } finally {
    await rollingCancelContext.close();
  }

  const importCancelContext = await browser.newContext();
  try {
    const page = await importCancelContext.newPage();
    await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(page, 1, { source: "@SYSTEM_TITLE\nINPUT\nTINPUT 2500,7\nPRINTL timed-out\nINPUT\nRETURN\n" });
    await page.locator("#select-folder").click();
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "1");
    await page.locator("#open-editor").click();
    await page.locator("#editor-tab-diagnostics-btn").click();
    await page.locator("#editor-replay-record").click();
    await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await page.locator("#close-editor").click();
    await page.locator("#command-input").fill("1");
    await page.locator("#command-input").press("Enter");
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
    await page.locator("#open-editor").click();
    await page.locator("#editor-tab-diagnostics-btn").click();
    const download = page.waitForEvent("download");
    await page.locator("#editor-replay-export").click();
    const path = await (await download).path();
    await page.evaluate(() => {
      const original = Worker.prototype.postMessage;
      Worker.prototype.postMessage = function (message, ...args) {
        if (window.holdReplaySnapshot && message.packet instanceof ArrayBuffer &&
          new TextDecoder().decode(new Uint8Array(message.packet)).includes("snapshot")) {
          window.holdReplaySnapshot = false;
          window.releaseReplaySnapshot = () => original.call(this, message, ...args);
          return;
        }
        return original.call(this, message, ...args);
      };
      window.holdReplaySnapshot = true;
    });
    await page.locator("#editor-replay-file").setInputFiles(path);
    await page.waitForFunction(() => typeof window.releaseReplaySnapshot === "function");
    await page.locator("#close-editor").click();
    await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("timed-out"), null, { timeout: 6000 });
    assert.equal(await page.locator("#status").getAttribute("data-input-generation"), "3");
    await page.evaluate(() => window.releaseReplaySnapshot());
  } finally {
    await importCancelContext.close();
  }

  const publishContext = await browser.newContext();
  try {
    const publishPage = await publishContext.newPage();
    await publishPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(publishPage, 1, { source: "@SYSTEM_TITLE\nINPUT\nPRINTL step1\nINPUT\nRETURN\n" });
    await publishPage.locator("#select-folder").click();
    await publishPage.locator("#start-project").click();
    await publishPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "1");
    await publishPage.locator("#open-editor").click();
    await publishPage.locator("#editor-tab-diagnostics-btn").click();
    await publishPage.locator("#editor-replay-record").click();
    await publishPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await publishPage.locator("#close-editor").click();
    await publishPage.locator("#command-input").fill("1");
    await publishPage.locator("#command-input").press("Enter");
    await publishPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
    await publishPage.locator("#open-editor").click();
    await publishPage.locator("#editor-tab-diagnostics-btn").click();
    await publishPage.evaluate(() => {
      window.originalReplayObjectUrl = URL.createObjectURL;
      URL.createObjectURL = () => { throw new Error("injected publication failure"); };
    });
    await publishPage.locator("#editor-replay-export").click();
    await publishPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.includes("injected publication failure"));
    await publishPage.waitForFunction(() => !document.querySelector("#editor-replay-export")?.disabled);
    assert.equal(await publishPage.locator("#editor-replay-record").isDisabled(), true);
    await publishPage.evaluate(() => { URL.createObjectURL = window.originalReplayObjectUrl; });
    const download = publishPage.waitForEvent("download");
    await publishPage.locator("#editor-replay-export").click();
    const path = await (await download).path();
    assert.equal(decode(gunzipSync(await readFile(path)), { useBigInt64: true }).steps.length, 1);
  } finally {
    await publishContext.close();
  }

  const pausedContext = await browser.newContext({ viewport: { width: 1280, height: 900 } });
  try {
    const pausedPage = await pausedContext.newPage();
    await pausedPage.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await installProject(pausedPage, 1, {
      source: '@SYSTEM_TITLE\nINPUT\nPRINTSL LOADTEXT("value.txt")\nPRINTL continued after rollback\nINPUT\nRETURN\n',
      replayText: "original value",
    });
    await pausedPage.locator("#open-settings").click();
    await pausedPage.locator("#setting-debug-mode").check();
    await pausedPage.locator("#setting-hot-reload").uncheck();
    await pausedPage.locator("#open-settings").click();
    await pausedPage.locator("#select-folder").click();
    await pausedPage.locator("#start-project").click();
    await pausedPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
    await pausedPage.locator("#open-editor").click();
    await pausedPage.locator("#editor-tab-source-btn").click();
    await pausedPage.locator("#editor-source").evaluate(source => {
      const line = source.value.indexOf("PRINTL ");
      source.setSelectionRange(line, line);
    });
    await pausedPage.locator("#editor-source-lines").press("Enter");
    await pausedPage.waitForFunction(() => document.querySelector("#editor-breakpoints")?.textContent.includes("●"));
    await pausedPage.locator("#editor-tab-diagnostics-btn").click();
    await pausedPage.locator("#editor-replay-record").click();
    await pausedPage.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
    await pausedPage.locator("#close-editor").click();
    await pausedPage.locator("#command-input").fill("1");
    await pausedPage.locator("#command-input").press("Enter");
    await pausedPage.waitForFunction(() => document.querySelector("#status")?.textContent.startsWith("Paused:"));
    await pausedPage.locator("#open-editor").click();
    await pausedPage.locator("#editor-tab-diagnostics-btn").click();
    const download = pausedPage.waitForEvent("download");
    await pausedPage.locator("#editor-replay-export").click();
    const path = await (await download).path();
    await pausedPage.evaluate(() => { window.replayText = "changed value"; });
    await pausedPage.locator("#editor-replay-file").setInputFiles(path);
    await assertReplayImport(pausedPage, /diverged/);
    assert.match(await pausedPage.locator("#console").innerText(), /original value/);
    assert.doesNotMatch(await pausedPage.locator("#console").innerText(), /changed value|continued after rollback/);
    await pausedPage.locator("#editor-tab-debugger-btn").click();
    await pausedPage.locator("#editor-debug-continue").click();
    await pausedPage.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer" &&
      document.querySelector("#console")?.textContent.includes("continued after rollback"));
  } finally {
    await pausedContext.close();
  }
} finally {
  await browser.close();
}

console.log("replay import browser ok");
