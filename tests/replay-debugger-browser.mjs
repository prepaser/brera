import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { gunzipSync } from "node:zlib";
import { decode } from "@msgpack/msgpack";
import { launchChromium } from "./lib/browser.mjs";
import { assertReplayImport } from "./lib/replay.mjs";

const browser = await launchChromium();
try {
  for (const rolling of [false, true]) {
    const page = await browser.newPage({ viewport: { width: 1280, height: 900 } });
    try {
      await page.goto(new URL("../brera.html", import.meta.url).href);
      await page.evaluate(() => {
        const source = "@SYSTEM_TITLE\nINPUT\nPRINTL reached\nINPUT\nRETURN\n";
        const file = { kind: "file", name: "TEST.ERB", async getFile() { return new File([source], this.name); } };
        window.showDirectoryPicker = async () => ({
          kind: "directory", name: "replay-breakpoint",
          async getFileHandle(name) { if (name === file.name) return file; throw new DOMException("missing", "NotFoundError"); },
          async getDirectoryHandle() { throw new DOMException("missing", "NotFoundError"); },
          async *entries() { yield [file.name, file]; },
        });
      });
      await page.locator("#open-settings").click();
      await page.locator("#setting-debug-mode").check();
      await page.locator("#setting-hot-reload").uncheck();
      if (rolling) await page.locator("#setting-rolling-replay").check();
      await page.locator("#open-settings").click();
      await page.locator("#select-folder").click();
      await page.locator("#start-project").click();
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
      await page.locator("#open-editor").click();
      await page.locator("#editor-tab-diagnostics-btn").click();
      if (!rolling) {
        await page.locator("#editor-replay-record").click();
        await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent.startsWith("Recording"));
      }
      await page.locator("#editor-tab-source-btn").click();
      await page.locator("#editor-source").evaluate((source) => {
        const line = source.value.indexOf("PRINTL ");
        source.setSelectionRange(line, line);
      });
      await page.locator("#editor-source-lines").press("Enter");
      if (rolling) {
        await page.waitForFunction(() => document.querySelector("#editor-breakpoints")?.textContent.includes("●"));
        await page.locator("#editor-tab-diagnostics-btn").click();
        let ready = false;
        for (let attempt = 0; attempt < 20 && !ready; attempt += 1) {
          const download = page.waitForEvent("download", { timeout: 1_000 }).catch(() => null);
          await page.locator("#editor-replay-recent").click();
          const event = await download;
          if (event) {
            const snapshot = decode(gunzipSync(await readFile(await event.path())), { useBigInt64: true });
            ready = snapshot.breakpoints.length === 1;
          }
        }
        assert.equal(ready, true, "rolling recording did not adopt the breakpoint");
      } else {
        await page.waitForFunction(() => document.querySelector("#editor-status")?.textContent.includes("Stop replay recording"));
        assert.doesNotMatch(await page.locator("#editor-breakpoints").textContent(), /[●○]/);
      }
      await page.locator("#close-editor").click();
      await page.locator("#command-input").fill("1");
      await page.locator("#command-input").press("Enter");
      if (rolling) {
        await page.waitForFunction(() => document.querySelector("#status")?.textContent.startsWith("Paused:"));
      } else {
        await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer" && document.querySelector("#console")?.textContent.includes("reached"));
      }
      await page.locator("#open-editor").click();
      await page.locator("#editor-tab-diagnostics-btn").click();
      const download = page.waitForEvent("download");
      await page.locator(rolling ? "#editor-replay-recent" : "#editor-replay-export").click();
      const path = await (await download).path();
      const replay = decode(gunzipSync(await readFile(path)), { useBigInt64: true });
      assert.equal(replay.steps.length, 1);
      assert.equal(replay.breakpoints.length, Number(rolling));
      await page.locator("#editor-replay-file").setInputFiles(path);
      await assertReplayImport(page, undefined, 30_000);
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
}
console.log("replay debugger browser ok");
