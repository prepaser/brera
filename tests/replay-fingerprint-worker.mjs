import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const make = async (entry, plugins = []) => (await build({ entryPoints: [entry], bundle: true, format: "iife", platform: "browser", write: false, plugins })).outputFiles[0].text;
const worker = await make("web/runtime/worker.ts", [{ name: "stub-wasm", setup(build) {
  build.onResolve({ filter: /^@brera\/wasm$/ }, () => ({ path: "stub", namespace: "stub" }));
  build.onLoad({ filter: /.*/, namespace: "stub" }, () => ({ contents: "export default () => {}; export class Runtime {}", loader: "js" }));
} }]);
const replay = (await build({ stdin: { contents: 'import { projectFingerprint } from "./web/runtime/replay.ts"; globalThis.fingerprint = projectFingerprint;', resolveDir: process.cwd(), loader: "ts" }, bundle: true, format: "iife", platform: "browser", write: false })).outputFiles[0].text;
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<html></html>");
  await page.addScriptTag({ content: replay });
  const result = await page.evaluate(async source => {
    const value = { sources: ["hello 한국어".repeat(700000), "second"], bytes: new Uint8Array([1, 2, 3]) };
    globalThis.__BRERA_WORKER_SOURCE__ = undefined;
    const expected = await fingerprint(value);
    globalThis.__BRERA_WORKER_SOURCE__ = source;
    let exchanges = 0;
    const OriginalWorker = globalThis.Worker;
    globalThis.Worker = class extends OriginalWorker {
      postMessage(message, ...args) {
        if (message === "flush") exchanges++;
        return super.postMessage(message, ...args);
      }
    };
    const actual = await fingerprint(value);
    const abort = new AbortController();
    const pending = fingerprint(value, abort.signal);
    abort.abort();
    let cancelled = false;
    try { await pending; } catch (error) { cancelled = error.name === "AbortError"; }
    return { expected, actual, cancelled, exchanges };
  }, worker);
  assert.equal(result.actual, result.expected);
  assert.equal(result.cancelled, true);
  assert.ok(result.exchanges > 0);
} finally { await browser.close(); }
console.log("replay fingerprint worker ok");
