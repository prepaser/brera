import assert from "node:assert/strict";
import { createServer } from "node:http";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  stdin: {
    contents: 'export { createQuickShortcuts } from "./web/runtime/quick-shortcuts.ts"; export { readSettingsStrict, flushSettingsWrites } from "./web/runtime/settings-store.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "Review",
});
const html = '<!doctype html><input id="setting-quick-save-shortcut"><input id="setting-quick-load-shortcut"><div id="quick-shortcut-status"></div>';
const server = createServer((_req, res) => res.writeHead(200, {"content-type":"text/html"}).end(html));
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await launchChromium();
try {
  for (const fallback of [false, true]) {
    const context = await browser.newContext();
    const pages = [await context.newPage(), await context.newPage()];
    try {
      for (const page of pages) {
        await page.goto(origin);
        await page.evaluate(fallback => {
          if (fallback) Object.defineProperty(navigator, "locks", { value: undefined, configurable: true });
          const now = Date.now;
          globalThis.reviewAdvance = (delta) => { Date.now = () => now() + delta; };
        }, fallback);
        await page.addScriptTag({ content: bundle.outputFiles[0].text });
        await page.evaluate(async () => {
          const shortcuts = Review.createQuickShortcuts({ save: null, load: null, canRun: () => false });
          await shortcuts.ready;
        });
      }
      const [a, b] = pages;
      await a.evaluate(() => {
        const original = IDBDatabase.prototype.transaction;
        let armed = true;
        IDBDatabase.prototype.transaction = function(...args) {
          const tx = original.apply(this, args);
          if (armed && this.name === "brera-settings" && args[1] === "readonly") {
            armed = false;
            Object.defineProperty(tx, "oncomplete", {
              configurable: true,
              set(callback) {
                tx.addEventListener("complete", event => {
                  globalThis.reviewRelease = () => callback.call(tx, event);
                }, { once: true });
              },
            });
          }
          return tx;
        };
      });
      await a.locator("#setting-quick-save-shortcut").focus();
      await a.keyboard.press("F6");
      await a.waitForFunction(() => typeof globalThis.reviewRelease === "function");
      await a.evaluate(() => reviewAdvance(301_000));
      await b.evaluate(() => reviewAdvance(301_000));
      await b.locator("#setting-quick-load-shortcut").focus();
      await b.keyboard.press("F7");
      let whileHeld = null;
      if (fallback) {
        for (let attempt = 0; attempt < 100; attempt++) {
          whileHeld = await b.evaluate(() => Review.readSettingsStrict("quick-shortcuts"));
          if (whileHeld?.load?.code === "F7") break;
          await b.waitForTimeout(40);
        }
        assert.equal(whileHeld?.load?.code, "F7");
      } else {
        await b.waitForTimeout(300);
        whileHeld = await b.evaluate(() => Review.readSettingsStrict("quick-shortcuts"));
      }
      await a.evaluate(() => reviewRelease());
      await Promise.all(pages.map(page => page.evaluate(() => Review.flushSettingsWrites())));
      const final = await b.evaluate(() => Review.readSettingsStrict("quick-shortcuts"));
      console.log(JSON.stringify({ fallback, whileHeld, final }));
      assert.equal(final.save.code, "F6");
      assert.equal(final.load.code, "F7");
    } finally {
      await context.close();
    }
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
