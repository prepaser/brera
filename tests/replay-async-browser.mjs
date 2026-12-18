import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { gzipSync, gunzipSync } from "node:zlib";
import { decode, encode } from "@msgpack/msgpack";
import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-replay-async-");
const html = await readFile("brera.html");
const server = createServer((_request, response) => {
  response.writeHead(200, {
    "content-type": "text/html; charset=utf-8",
    "cross-origin-opener-policy": "same-origin",
    "cross-origin-embedder-policy": "require-corp",
  });
  response.end(html);
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
try {
  const cases = [
    {
      name: "status",
      delay: true,
      source: '@SYSTEM_TITLE\nINPUT\nLOCAL = ASYNC("DONE")\nPRINTFORML STATUS={ASYNCSTATUS(LOCAL)}\nASYNCWAIT LOCAL\nPRINTL DONE\nINPUT\nRETURN\n@DONE()\n#FUNCTION\nRETURNF 42\n',
      output: /STATUS=2/,
    },
    {
      name: "shared",
      delay: false,
      source: '@SYSTEM_TITLE\nINPUT\nLOCAL:1 = ASYNCMEM(1, "i32")\nLOCAL = ASYNC("UPDATE", LOCAL:1)\nASYNCWAIT LOCAL\nPRINTFORML VALUE={ASYNCMEMGET(LOCAL:1, 0)}\nPRINTFORML RELEASE={ASYNCRELEASE(LOCAL)}\nASYNCMEMFREE LOCAL:1\nPRINTL DONE\n$NEXT\nINPUT\nLOCAL:2 = ASYNCMEM(1, "i32")\nPRINTFORML NEXT={LOCAL:2}\nASYNCMEMFREE LOCAL:2\nGOTO NEXT\n@UPDATE(ARG)\n#FUNCTION\nRETURNF ASYNCMEMADD(ARG, 0, 17)\n',
      output: /VALUE=17[\s\S]*RELEASE=1/,
    },
    {
      name: "cancel",
      delay: false,
      source: '@SYSTEM_TITLE\nINPUT\nLOCAL = ASYNC("SPIN")\nPRINTFORML CANCEL={ASYNCCANCEL(LOCAL)}\nASYNCWAIT LOCAL\nPRINTFORML STATUS={ASYNCSTATUS(LOCAL)}\nPRINTL DONE\nINPUT\nRETURN\n@SPIN()\n#FUNCTION\nWHILE 1\nWEND\nRETURNF 0\n',
      output: /CANCEL=1[\s\S]*STATUS=4/,
    },
  ];
  for (const test of cases) {
    const page = await browser.newPage();
    try {
      await page.goto(`http://127.0.0.1:${server.address().port}/`);
      await page.evaluate(({ source }) => {
        const post = Worker.prototype.postMessage;
        const decoder = new TextDecoder();
        Worker.prototype.postMessage = function (message, transfer) {
          const packet = message?.packet instanceof ArrayBuffer ? decoder.decode(message.packet) : "";
          if (globalThis.replayingFixture && packet.includes("taskStartOwned")) globalThis.replayTaskStarts += 1;
          if (globalThis.delayFirstHostResponse && packet.includes("hostResponse")) {
            globalThis.delayFirstHostResponse = false;
            globalThis.delayedHostResponse = true;
            setTimeout(() => post.call(this, message, transfer), 500);
            return;
          }
          return post.call(this, message, transfer);
        };
        const file = { kind: "file", name: "MAIN.ERB", async getFile() { return new File([source], this.name, { lastModified: 1 }); } };
        window.showDirectoryPicker = async () => ({
          kind: "directory", name: "replay-async",
          async getFileHandle(name) { if (name === file.name) return file; throw new DOMException("missing", "NotFoundError"); },
          async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
          async *entries() { yield [file.name, file]; },
        });
      }, test);
      await page.locator("#select-folder").click();
      await page.locator("#start-project").click();
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer", null, { timeout: 30_000 });
      await page.locator("#open-editor").click();
      await page.locator("#editor-tab-diagnostics-btn").click();
      await page.locator("#editor-replay-record").click();
      await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
      await page.locator("#close-editor").click();
      await page.locator("#command-input").fill("1");
      await page.evaluate(delay => { globalThis.delayFirstHostResponse = delay; }, test.delay);
      await page.locator("#input-line").evaluate(form => form.requestSubmit());
      await page.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("DONE") && document.querySelector("#status")?.dataset.inputKind === "integer", null, { timeout: 30_000 });
      assert.match(await page.locator("#console").innerText(), test.output);
      if (test.delay) assert.equal(await page.evaluate(() => globalThis.delayedHostResponse), true);
      await page.locator("#open-editor").click();
      await page.locator("#editor-tab-diagnostics-btn").click();
      const downloading = page.waitForEvent("download");
      await page.locator("#editor-replay-export").click();
      const path = join(directory, `${test.name}.brera-replay`);
      await (await downloading).saveAs(path);
      await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent === "Replay exported.");
      if (test.name === "shared") {
        await page.locator("#close-editor").click();
        await page.locator("#command-input").fill("2");
        await page.locator("#input-line").evaluate(form => form.requestSubmit());
        await page.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("NEXT=2") && document.querySelector("#status")?.dataset.inputKind === "integer");
        await page.locator("#open-editor").click();
        await page.locator("#editor-tab-diagnostics-btn").click();
        const invalid = decode(gunzipSync(await readFile(path)), { useBigInt64: true });
        invalid.steps[0].outputDigest = "0".repeat(64);
        await page.locator("#editor-replay-file").setInputFiles({ name: "invalid.brera-replay", mimeType: "application/octet-stream", buffer: gzipSync(encode(invalid, { useBigInt64: true })) });
        await assertReplayImport(page, /diverged/, 45_000);
        await page.locator("#close-editor").click();
        await page.locator("#command-input").fill("3");
        await page.locator("#input-line").evaluate(form => form.requestSubmit());
        await page.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("NEXT=3") && document.querySelector("#status")?.dataset.inputKind === "integer");
        await page.locator("#open-editor").click();
        await page.locator("#editor-tab-diagnostics-btn").click();
      }
      await page.evaluate(() => { globalThis.replayingFixture = true; globalThis.replayTaskStarts = 0; });
      await page.locator("#editor-replay-file").setInputFiles(path);
      await assertReplayImport(page, undefined, 45_000);
      assert.match(await page.locator("#console").innerText(), test.output);
      assert.equal(await page.evaluate(() => globalThis.replayTaskStarts), 0);
      if (test.name === "shared") {
        await page.locator("#close-editor").click();
        await page.locator("#command-input").fill("4");
        await page.locator("#input-line").evaluate(form => form.requestSubmit());
        await page.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("NEXT=2") && document.querySelector("#status")?.dataset.inputKind === "integer");
        assert.doesNotMatch(await page.locator("#console").innerText(), /NEXT=3/);
      }
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
  await rm(directory, { recursive: true, force: true });
}
console.log("async replay browser ok");
