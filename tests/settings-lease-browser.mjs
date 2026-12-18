import assert from "node:assert/strict";
import { createServer } from "node:http";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  stdin: {
    contents: 'export { RecentSelectionHistory } from "./web/runtime/recent-selection-store.ts"; export { readSettingsStrict } from "./web/runtime/settings-store.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "Review",
});
const server = createServer((_req, res) => res.writeHead(200, {"content-type":"text/html"}).end("<!doctype html>"));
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
          globalThis.reviewAdvance = delta => { Date.now = () => now() + delta; };
        }, fallback);
        await page.addScriptTag({ content: bundle.outputFiles[0].text });
        await page.evaluate(async () => {
          globalThis.reviewWarnings = [];
          globalThis.reviewHistory = new Review.RecentSelectionHistory((_state, warning) => reviewWarnings.push(warning ?? ""));
          await reviewHistory.ready;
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
        globalThis.reviewPending = reviewHistory.rememberProject({kind:"url", name:"A", url:"https://example.test/a/"});
      });
      await a.waitForFunction(() => typeof globalThis.reviewRelease === "function");
      await a.evaluate(() => reviewAdvance(301_000));
      await b.evaluate(() => reviewAdvance(301_000));
      await b.evaluate(() => {
        globalThis.reviewPending = reviewHistory.rememberProject({kind:"url", name:"B", url:"https://example.test/b/"});
      });
      let whileHeld = null;
      if (fallback) {
        for (let attempt = 0; attempt < 100; attempt++) {
          whileHeld = await b.evaluate(() => Review.readSettingsStrict("recent-selections"));
          if (whileHeld?.projects?.some(launch => launch.source.name === "B")) break;
          await b.waitForTimeout(40);
        }
        assert.deepEqual(whileHeld.projects.map(launch => launch.source.name), ["B"]);
      } else {
        await b.waitForTimeout(300);
        whileHeld = await b.evaluate(() => Review.readSettingsStrict("recent-selections"));
      }
      await a.evaluate(() => reviewRelease());
      await Promise.all(pages.map(page => page.evaluate(() => reviewPending)));
      const final = await b.evaluate(() => Review.readSettingsStrict("recent-selections"));
      const names = final.projects.map(launch => launch.source.name);
      const warnings = await Promise.all(pages.map(page => page.evaluate(() => reviewWarnings)));
      console.log(JSON.stringify({ fallback, whileHeld: whileHeld?.projects?.map(launch=>launch.source.name) ?? null, names, warnings }));
      assert.deepEqual(new Set(names), new Set(["A", "B"]));
      assert.ok(warnings.flat().every(warning => warning === ""));
    } finally {
      await context.close();
    }
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
