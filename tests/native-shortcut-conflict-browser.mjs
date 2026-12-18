import assert from "node:assert/strict";
import { createServer } from "node:http";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  stdin: {
    contents: 'export { createQuickShortcuts } from "./web/runtime/quick-shortcuts.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "Test",
});
const html = '<input id="setting-quick-save-shortcut"><input id="setting-quick-load-shortcut"><div id="quick-shortcut-status"></div>';
const server = createServer((_request, response) => response.writeHead(200, { "content-type": "text/html" }).end(html));
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
try {
  for (const changed of [false, true]) {
    const page = await browser.newPage();
    try {
      await page.goto(`http://127.0.0.1:${server.address().port}`);
      await page.evaluate(() => {
        const shortcut = code => ({ code, ctrl: false, alt: false, shift: false, meta: false });
        globalThis.nativeState = JSON.stringify({ save: shortcut("F8"), load: shortcut("F9") });
        globalThis.nativeWrites = 0;
        globalThis.__BRERA_DESKTOP_NONCE__ = "test";
        globalThis.breraDesktopBeginSettingsWriter = async () => 1;
        globalThis.breraDesktopReadSettings = async () => {
          const value = nativeState;
          if (globalThis.holdRead) {
            globalThis.holdRead = false;
            await new Promise(resolve => { globalThis.releaseRead = resolve; });
          }
          return value;
        };
        globalThis.breraDesktopWriteSettings = async (_key, value) => {
          nativeWrites += 1;
          nativeState = value;
        };
        globalThis.breraDesktopCompareSettings = async (_key, expected, value) => {
          if (nativeState !== expected) return false;
          nativeWrites += 1;
          nativeState = value;
          return true;
        };
      });
      await page.addScriptTag({ content: bundle.outputFiles[0].text });
      await page.evaluate(async () => {
        const shortcuts = Test.createQuickShortcuts({ save: null, load: null, canRun: () => false });
        await shortcuts.ready;
        globalThis.holdRead = true;
      });
      await page.locator("#setting-quick-save-shortcut").focus();
      await page.keyboard.press("F9");
      await page.waitForFunction(() => typeof globalThis.releaseRead === "function");
      await page.evaluate(changed => {
        if (changed) {
          const value = JSON.parse(nativeState);
          value.load.code = "F7";
          nativeState = JSON.stringify(value);
        }
        releaseRead();
      }, changed);
      if (changed) {
        await page.waitForFunction(() => JSON.parse(nativeState).save.code === "F9" && document.querySelector("#setting-quick-save-shortcut").value === "F9");
        assert.equal(await page.locator("#setting-quick-save-shortcut").inputValue(), "F9");
        assert.equal(await page.evaluate(() => JSON.parse(nativeState).load.code), "F7");
        assert.equal(await page.evaluate(() => nativeWrites), 1);
      } else {
        await page.waitForFunction(() => document.querySelector("#quick-shortcut-status").textContent.includes("Already assigned"));
        assert.equal(await page.evaluate(() => nativeWrites), 0);
        assert.equal(await page.locator("#setting-quick-save-shortcut").inputValue(), "F8");
      }
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
