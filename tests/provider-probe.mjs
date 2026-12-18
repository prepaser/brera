import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  stdin: {
    contents: `import { createUrlProvider } from ${JSON.stringify("./web/runtime/provider.ts")}; export { createUrlProvider }; export { readBoundedResponse, digestBoundedResponse } from ${JSON.stringify("./web/runtime/provider-http.ts")};`,
    resolveDir: process.cwd(),
    sourcefile: "provider-probe-entry.ts",
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "BreraProviderProbe",
  platform: "browser",
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto("about:blank");
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  const result = await page.evaluate(async () => {
    const create = BreraProviderProbe.createUrlProvider;
    const readBoundedResponse = BreraProviderProbe.readBoundedResponse;
    const digestBoundedResponse = BreraProviderProbe.digestBoundedResponse;
    const realRandomUUID = globalThis.crypto.randomUUID;
    globalThis.crypto.randomUUID = () => "provider-probe-uuid";
    const realFetch = globalThis.fetch;
    const realSetTimeout = globalThis.setTimeout;
    const realClearTimeout = globalThis.clearTimeout;
    const calls = [];
    let mode = "";
    let bodyCancels = 0;
    let startedResolve = () => {};
    let started = Promise.resolve();

    const setMode = (next) => {
      mode = next;
      started = new Promise((resolve) => { startedResolve = resolve; });
    };
    globalThis.fetch = (input, init = {}) => {
      calls.push({ mode, method: init.method ?? "GET" });
      startedResolve();
      if (mode === "network-error") return Promise.reject(new TypeError("network unavailable"));
      if (mode === "pending-support") {
        return new Promise((resolve, reject) => {
          init.signal?.addEventListener("abort", () => reject(init.signal.reason), { once: true });
        });
      }
      if (mode === "pending-ignore") return new Promise(() => {});
      if (mode === "body-read" || mode === "body-status") {
        const body = new ReadableStream({
          start(controller) {
            controller.enqueue(new Uint8Array([1]));
          },
          cancel() {
            bodyCancels += 1;
          },
        });
        return Promise.resolve(new Response(body, {
          status: mode === "body-status" ? 500 : 200,
          ...(mode === "body-read" ? { headers: { "content-length": "999999999" } } : {}),
        }));
      }
      const status = Number(mode);
      return Promise.resolve(new Response(null, { status }));
    };

    const withShortProbeTimer = async (operation) => {
      globalThis.setTimeout = (callback, milliseconds, ...args) => realSetTimeout(
        callback,
        milliseconds === 30_000 ? 10 : milliseconds,
        ...args,
      );
      try {
        return await operation();
      } finally {
        globalThis.setTimeout = realSetTimeout;
      }
    };

    const errors = {};
    const controller = new AbortController();
    setMode("pending-support");
    const cancelled = create("https://probe.invalid/cancel/", undefined, controller.signal);
    await started;
    const reason = new DOMException("cancelled", "AbortError");
    controller.abort(reason);
    try {
      await cancelled;
    } catch (error) {
      errors.cancelled = { name: error.name, same: error === reason };
    }

    setMode("pending-ignore");
    try {
      await withShortProbeTimer(() => create("https://probe.invalid/timeout/"));
    } catch (error) {
      errors.timeout = { name: error.name, message: error.message };
    }

    const kinds = {};
    for (const status of [405, 501, 207]) {
      setMode(String(status));
      kinds[status] = (await create(`https://probe.invalid/status-${status}/`)).kind;
    }
    setMode("network-error");
    kinds.network = (await create("https://probe.invalid/network/")).kind;

    const staleController = new AbortController();
    const staleReason = new DOMException("stale", "AbortError");
    staleController.abort(staleReason);
    const before = calls.length;
    try {
      await create("https://probe.invalid/stale/", undefined, staleController.signal);
    } catch (error) {
      errors.stale = { name: error.name, same: error === staleReason, fetches: calls.length - before };
    }

    const oversizedResponse = new Response(new ReadableStream({
      start(controller) {
        controller.enqueue(new Uint8Array([1]));
      },
      cancel() {
        bodyCancels += 1;
      },
    }), { headers: { "content-length": "999999999" } });
    try {
      await readBoundedResponse(oversizedResponse, "read", 1);
    } catch {}
    const oversizedDigestResponse = new Response(new ReadableStream({
      start(controller) {
        controller.enqueue(new Uint8Array([1]));
      },
      cancel() {
        bodyCancels += 1;
      },
    }), { headers: { "content-length": "invalid" } });
    try {
      await digestBoundedResponse(oversizedDigestResponse, "digest", 1);
    } catch {}
    let neverSettlingCancel = false;
    const neverSettlingResponse = new Response(new ReadableStream({
      start(controller) {
        controller.enqueue(new Uint8Array([1]));
      },
      cancel() {
        neverSettlingCancel = true;
        return new Promise(() => {});
      },
    }), { headers: { "content-length": "999999999" } });
    const promptHeaderResult = await Promise.race([
      readBoundedResponse(neverSettlingResponse, "prompt", 1)
        .then(() => "resolved", () => "rejected"),
      new Promise((resolve) => realSetTimeout(() => resolve("timeout"), 100)),
    ]);

    setMode("405");
    const http = await create("https://probe.invalid/body/");
    setMode("body-read");
    await http.readFile("oversized").catch(() => undefined);
    setMode("body-status");
    await http.readFile("status").catch(() => undefined);
    await http.captureFileRevision(["status"]).catch(() => undefined);

    globalThis.fetch = realFetch;
    globalThis.setTimeout = realSetTimeout;
    globalThis.clearTimeout = realClearTimeout;
    globalThis.crypto.randomUUID = realRandomUUID;
    return { errors, kinds, calls, bodyCancels, neverSettlingCancel, promptHeaderResult };
  });
  assert.deepEqual(result.errors.cancelled, { name: "AbortError", same: true });
  assert.equal(result.errors.timeout.name, "TimeoutError", JSON.stringify(result));
  assert.match(result.errors.timeout.message, /timed out/i);
  assert.deepEqual(result.errors.stale, { name: "AbortError", same: true, fetches: 0 });
  assert.equal(result.kinds[405], "http");
  assert.equal(result.kinds[501], "http");
  assert.equal(result.kinds[207], "webdav");
  assert.equal(result.kinds.network, "http");
  assert.equal(result.bodyCancels, 5, JSON.stringify(result));
  assert.deepEqual(
    { cancel: result.neverSettlingCancel, result: result.promptHeaderResult },
    { cancel: true, result: "rejected" },
  );
} finally {
  await browser.close();
}

console.log("provider probe ok");
