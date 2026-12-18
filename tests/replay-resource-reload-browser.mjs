import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";

import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";

const html = await readFile(new URL("../brera.html", import.meta.url));
const server = createServer((_, response) =>
  response.writeHead(200, { "content-type": "text/html" }).end(html));
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}/`;
const browser = await launchChromium();

async function selectProject(page) {
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
}

async function submit(page, result) {
  await page.locator("#command-input").fill("1");
  await page.locator("#input-line").evaluate(form => form.requestSubmit());
  await page.waitForFunction(text => document.querySelector("#status")?.dataset.inputKind === "integer" &&
    document.querySelector("#console")?.textContent.includes(text), result);
}

async function diagnostics(page) {
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
}

async function record(page) {
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
}

async function setHotReload(page, enabled) {
  await page.locator("#open-settings").click();
  if (enabled) {
    await page.locator("#setting-hot-reload-poll").fill("1");
    await page.locator("#setting-local-resource-poll").fill("1");
  }
  await page.locator("#setting-hot-reload").setChecked(enabled);
  await page.locator("#open-settings").click();
}

const waitForReload = (page) =>
  page.waitForFunction(() => document.querySelector("#status")?.textContent === "Resources reloaded");

try {
  const moved = await browser.newPage();
  try {
    await moved.goto(origin);
    await moved.evaluate(async () => {
      const root = await navigator.storage.getDirectory();
      const project = await root.getDirectoryHandle("same-resource-bytes", { create: true });
      const resources = await project.getDirectoryHandle("resources", { create: true });
      const asset = await resources.getFileHandle("a.txt", { create: true });
      const source = await project.getFileHandle("MAIN.ERB", { create: true });
      const write = async (file, text) => {
        const output = await file.createWritable();
        await output.write(text);
        await output.close();
      };
      await write(asset, "\uFEFFred");
      await write(source, '@SYSTEM_TITLE\nINPUT\nSAVETEXT "blue", "resources/a.txt"\nPRINTL memory-ready\nINPUT\nPRINTSL LOADTEXT("resources/a.txt")\nINPUT\nSAVETEXT "blue", "resources/a.txt"\nPRINTL disk-ready\nINPUT\nRETURN\n');
      window.readAsset = async () => [...new Uint8Array(await (await asset.getFile()).arrayBuffer())];
      window.showDirectoryPicker = async () => project;
    });
    await selectProject(moved);
    await moved.locator("#open-settings").click();
    await moved.locator("#setting-memory-only-writes").check();
    await moved.locator("#setting-hot-reload").uncheck();
    await moved.locator("#open-settings").click();
    await submit(moved, "memory-ready");
    assert.deepEqual(await moved.evaluate(() => window.readAsset()), [239, 187, 191, 114, 101, 100]);
    await diagnostics(moved);
    await record(moved);
    await moved.locator("#close-editor").click();
    await submit(moved, "blue");
    await moved.locator("#open-settings").click();
    await moved.locator("#setting-memory-only-writes").uncheck();
    await moved.locator("#open-settings").click();
    await submit(moved, "disk-ready");
    assert.deepEqual(await moved.evaluate(() => window.readAsset()), [239, 187, 191, 98, 108, 117, 101]);
    await setHotReload(moved, true);
    await waitForReload(moved);
    await setHotReload(moved, false);
    await diagnostics(moved);
    const download = moved.waitForEvent("download");
    await moved.locator("#editor-replay-export").click();
    await moved.locator("#editor-replay-file").setInputFiles(await (await download).path());
    await assertReplayImport(moved);
  } finally {
    await moved.close();
  }

  for (const [unstable, layered, sourceChange] of [[false, false], [true, false], [true, true], [true, true, true]]) {
    const page = await browser.newPage();
    try {
      await page.goto(origin);
      await page.evaluate(({ unstable, layered, sourceChange }) => {
        window.revisionReads = [];
        window.editResource = false;
        const file = (name, read) => ({ kind: "file", name, async getFile() {
          return new File([read()], name, { lastModified: 1 });
        } });
        const source = file("MAIN.ERB", () => sourceChange
          ? `@SYSTEM_TITLE\nINPUT\nCALL DISPLAY\nINPUT\nRETURN\n@DISPLAY\nPRINTL ${window.editResource ? "updated" : "original"}\nRETURN\n`
          : "@SYSTEM_TITLE\nINPUT\nRETURN\n");
        const asset = file("a.txt", () => {
          if (!window.editResource) return "red";
          const text = unstable && window.revisionReads.length === (sourceChange ? 4 : 1) ? "teal" : "blue";
          window.revisionReads.push(text);
          return text;
        });
        const directory = (name, entries) => ({
          kind: "directory", name,
          async getFileHandle(child) {
            if (entries[child]?.kind === "file") return entries[child];
            throw new DOMException("missing", "NotFoundError");
          },
          async getDirectoryHandle(child) {
            if (entries[child]?.kind === "directory") return entries[child];
            throw new DOMException("missing", "NotFoundError");
          },
          async *entries() { yield* Object.entries(entries); },
        });
        const root = directory("verified-resources", {
          "MAIN.ERB": source, resources: directory("resources", { "a.txt": asset }),
        });
        const roots = layered ? [directory("extension", {
          "extension.json": file("extension.json", () => JSON.stringify({ apiVersion: 1, id: "receipt-check", priority: 10, targets: ["*"] })),
        }), root] : [root];
        window.showDirectoryPicker = async () => roots.shift();
      }, { unstable, layered, sourceChange });
      if (layered) {
        await page.locator("#select-extension").click();
        await page.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent !== "None");
      }
      await selectProject(page);
      await page.evaluate(() => { window.editResource = true; });
      await setHotReload(page, true);
      if (sourceChange) {
        await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hot reload applied");
      } else await waitForReload(page);
      const reads = await page.evaluate(() => window.revisionReads.slice());
      const expected = sourceChange ? ["blue", "blue", "blue", "blue", "teal", "blue"]
        : layered ? ["blue", "teal", "blue", "blue", "blue", "blue", "blue", "blue"]
          : unstable ? ["blue", "teal", "blue", "blue"] : ["blue", "blue"];
      assert.deepEqual(reads.slice(0, expected.length), expected);
      await setHotReload(page, false);
      await diagnostics(page);
      await record(page);
    } finally {
      await page.close();
    }
  }

  for (const changesContent of [true, false]) {
    const page = await browser.newPage();
    try {
      await page.goto(origin);
      await page.evaluate(changesContent => {
        const file = (name, read) => ({
          kind: "file", name, async getFile() { return new File([await read()], name, { lastModified: 1 }); },
        });
        const directory = (name, entries) => ({
          kind: "directory", name,
          async getFileHandle(child) {
            if (entries[child]?.kind === "file") return entries[child];
            throw new DOMException("missing", "NotFoundError");
          },
          async getDirectoryHandle(child) {
            if (entries[child]?.kind === "directory") return entries[child];
            throw new DOMException("missing", "NotFoundError");
          },
          async *entries() { yield* Object.entries(entries); },
        });
        const source = file("MAIN.ERB", () =>
          '@SYSTEM_TITLE\nINPUT\nPRINTL armed\nINPUT\nSAVETEXT "blue", "resources/a.txt"\nPRINTL written\nTINPUT 650,7,1,"deadline"\nPRINTFORML timer-result={RESULT}\nINPUT\nRETURN\n');
        const asset = file("a.txt", () => changesContent ? "\uFEFFred" : "\uFEFFblue");
        const other = file("b.txt", async () => {
          if (window.holdOther) {
            await new Promise(resolve => { window.releaseOther = resolve; });
          }
          return "unchanged";
        });
        window.showDirectoryPicker = async () => directory("rolling-resource", {
          "MAIN.ERB": source, resources: directory("resources", { "a.txt": asset, "b.txt": other }),
        });
      }, changesContent);
      await page.locator("#open-settings").click();
      await page.locator("#setting-rolling-replay").check();
      await page.locator("#setting-memory-only-writes").check();
      await page.locator("#open-settings").click();
      await selectProject(page);
      await submit(page, "armed");
      await diagnostics(page);
      const download = page.waitForEvent("download");
      await page.locator("#editor-replay-recent").click();
      await download;
      await page.locator("#close-editor").click();
      await page.evaluate(() => { window.holdOther = true; });
      await submit(page, "written");
      if (changesContent) await page.waitForFunction(() => typeof window.releaseOther === "function");
      await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("timer-result=7"), null, { timeout: 10_000 });
      await page.evaluate(() => {
        window.holdOther = false;
        window.releaseOther?.();
      });
      if (!changesContent) assert.equal(await page.evaluate(() => typeof window.releaseOther), "undefined");
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
console.log("replay resource reload browser ok");
