import assert from "node:assert/strict";
import { createServer } from "node:http";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  stdin: {
    contents: 'export * from "./web/runtime/extension-preferences.ts"; export * from "./web/runtime/settings-store.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  format: "iife",
  globalName: "ExtensionPreferencesTest",
  platform: "browser",
  write: false,
});
const server = createServer((_, response) => response.end("<!doctype html>"));
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
try {
  const url = `http://127.0.0.1:${server.address().port}/`;
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(url);
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  const result = await page.evaluate(async () => {
    const { readExtensionPreferences: read, writeExtensionPreferences: write, readSettingsStrict, writeSettings } = ExtensionPreferencesTest;
    const signal = new AbortController().signal;
    const a = "extensions-a", b = "extensions-b";
    const values = (priority) => [["pkg", { id: "pkg", enabled: true, priority }]];
    await write([["unused", []]], signal);
    const absent = await readSettingsStrict("extension-preferences-v1");
    await writeSettings(values(10), a);
    assertEqual(await read(a), values(10));
    await write([[a, values(20)], [b, values(30)]], signal);
    const originalPut = IDBObjectStore.prototype.put;
    IDBObjectStore.prototype.put = function(value, key) {
      const request = originalPut.call(this, value, key);
      if (key === "extension-preferences-v1") request.addEventListener("success", () => this.transaction.abort(), { once: true });
      return request;
    };
    let failed = false;
    try { await write([[a, values(40)], [b, values(50)]], signal); }
    catch { failed = true; }
    finally { IDBObjectStore.prototype.put = originalPut; }
    const afterFailure = [await read(a), await read(b)];
    await write([[a, []]], signal);
    const reset = await read(a);
    const resetStored = await readSettingsStrict("extension-preferences-v1");
    const originalGet = IDBObjectStore.prototype.get;
    IDBObjectStore.prototype.get = function(key) {
      if (key === "extension-preferences-v1") throw new Error("forced preference read failure");
      return originalGet.call(this, key);
    };
    let readFailed = false;
    try { await read(b); } catch { readFailed = true; }
    finally { IDBObjectStore.prototype.get = originalGet; }
    return { absent, failed, afterFailure, reset, resetStored, readFailed };
    function assertEqual(left, right) {
      if (JSON.stringify(left) !== JSON.stringify(right)) throw new Error("legacy preference changed");
    }
  });
  assert.equal(result.absent, null);
  assert.equal(result.failed, true);
  assert.deepEqual(result.afterFailure, [[['pkg', { id: 'pkg', enabled: true, priority: 20 }]], [['pkg', { id: 'pkg', enabled: true, priority: 30 }]]]);
  assert.deepEqual(result.reset, []);
  assert.deepEqual(result.resetStored["extensions-a"], []);
  assert.equal(result.readFailed, true);

  const second = await context.newPage();
  await second.goto(url);
  await second.addScriptTag({ content: bundle.outputFiles[0].text });
  await Promise.all([page, second].map((tab, index) => tab.evaluate(index =>
    ExtensionPreferencesTest.writeExtensionPreferences(
      [[`extensions-concurrent-${index}`, [["pkg", { priority: index }]]]],
      new AbortController().signal,
    ), index)));
  const concurrent = await page.evaluate(() => Promise.all([0, 1].map(index =>
    ExtensionPreferencesTest.readExtensionPreferences(`extensions-concurrent-${index}`))));
  assert.deepEqual(concurrent, [[["pkg", { priority: 0 }]], [["pkg", { priority: 1 }]]]);

  const native = await browser.newPage();
  await native.goto(url);
  await native.addScriptTag({ content: bundle.outputFiles[0].text });
  const nativeResult = await native.evaluate(async () => {
    const values = new Map();
    globalThis.__BRERA_DESKTOP_NONCE__ = "test";
    globalThis.breraDesktopBeginSettingsWriter = async () => 1;
    let rejectRead = false;
    globalThis.breraDesktopReadSettings = async key => {
      if (rejectRead) throw new Error("forced native read failure");
      return values.get(key) ?? "";
    };
    globalThis.breraDesktopWriteSettings = async (key, value) => { values.set(key, value); };
    let reject = false;
    globalThis.breraDesktopCompareSettings = async (key, before, next) => {
      if (reject) throw new Error("forced native storage failure");
      if ((values.get(key) ?? "") !== before) return false;
      values.set(key, next);
      return true;
    };
    const { readExtensionPreferences: read, writeExtensionPreferences: write, writeSettings } = ExtensionPreferencesTest;
    const signal = new AbortController().signal;
    const a = "extensions-a", b = "extensions-b";
    const entry = priority => [["pkg", { id: "pkg", priority }]];
    await writeSettings(entry(10), a);
    const legacy = await read(a);
    await write([[a, entry(20)], [b, entry(30)]], signal);
    reject = true;
    let failed = false;
    try { await write([[a, entry(40)], [b, entry(50)]], signal); }
    catch { failed = true; }
    const afterFailure = [await read(a), await read(b)];
    rejectRead = true;
    let readFailed = false;
    try { await read(a); } catch { readFailed = true; }
    return { legacy, failed, afterFailure, readFailed };
  });
  assert.deepEqual(nativeResult.legacy, [["pkg", { id: "pkg", priority: 10 }]]);
  assert.equal(nativeResult.failed, true);
  assert.equal(nativeResult.readFailed, true);
  assert.deepEqual(nativeResult.afterFailure, [[["pkg", { id: "pkg", priority: 20 }]], [["pkg", { id: "pkg", priority: 30 }]]]);
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
console.log("extension preferences browser ok");
