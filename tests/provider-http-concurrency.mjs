import assert from "node:assert/strict";
import { createServer } from "node:http";
import { EventEmitter } from "node:events";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const bundle = await build({
  stdin: {
    contents: 'export { HttpFileProvider } from "./web/runtime/provider-http.ts"; export { ProjectFileStore } from "./web/runtime/project-file.ts";',
    resolveDir: process.cwd(),
    sourcefile: "provider-http-concurrency-entry.ts",
  },
  bundle: true,
  format: "iife",
  globalName: "HttpConcurrencyTest",
  platform: "browser",
  write: false,
});
const pending = new Map();
const events = new EventEmitter();
const server = createServer((request, response) => {
  const path = new URL(request.url, "http://127.0.0.1").pathname;
  if (path === "/") {
    response.end("<!doctype html>");
  } else if (path.endsWith("/NEW.txt")) {
    response.end("present");
  } else {
    const requests = pending.get(path) ?? [];
    requests.push(response);
    pending.set(path, requests);
    events.emit("request", path);
  }
});
await new Promise((resolve, reject) => {
  server.once("error", reject);
  server.listen(0, "127.0.0.1", resolve);
});

async function waitForRequests(path, count) {
  if ((pending.get(path)?.length ?? 0) >= count) return;
  await new Promise((resolve, reject) => {
    const timer = setTimeout(() => finish(new Error(`missing request ${path} ${count}`)), 10_000);
    const onRequest = (value) => {
      if (value === path && (pending.get(path)?.length ?? 0) >= count) finish();
    };
    function finish(error) {
      clearTimeout(timer);
      events.off("request", onRequest);
      if (error) reject(error); else resolve();
    }
    events.on("request", onRequest);
    onRequest(path);
  });
}

function respond(path, index, name, status = 200) {
  const response = pending.get(path)?.[index];
  assert.ok(response, `missing response ${path} ${index}`);
  response.writeHead(status, { "content-type": "text/html" });
  response.end(status === 200 ? `<a href="${name}.txt">${name}</a>` : "failed");
}

let browser;
try {
  browser = await launchChromium();
  const page = await browser.newPage();
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.addScriptTag({ content: bundle.outputFiles[0].text });
  async function create(name) {
    await page.evaluate((name) => {
      const provider = new HttpConcurrencyTest.HttpFileProvider(`${location.origin}/${name}/`);
      const wait = async (promise) => {
        let timer;
        try {
          return await Promise.race([
            promise,
            new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("listing did not settle")), 10_000); }),
          ]);
        } finally { clearTimeout(timer); }
      };
      globalThis.httpConcurrency = { provider, calls: [], controllers: [], wait };
    }, name);
  }
  async function start(mode, path = "") {
    await page.evaluate(({ mode, path }) => {
      const state = globalThis.httpConcurrency;
      const controller = new AbortController();
      state.controllers.push(controller);
      const signal = mode === "signal" || mode === "both" ? controller.signal : undefined;
      const progress = mode === "progress" || mode === "both" ? () => {} : undefined;
      state.calls.push(state.provider.list(path, signal, progress).then(
        (value) => ({ ok: true, paths: value.map((entry) => entry.path) }),
        (error) => ({ ok: false, name: error?.name, message: String(error?.message ?? error) }),
      ));
    }, { mode, path });
  }
  async function result(index) {
    return page.evaluate((index) => globalThis.httpConcurrency.wait(globalThis.httpConcurrency.calls[index]), index);
  }
  async function cached(path = "") {
    return page.evaluate(async (path) => {
      const state = globalThis.httpConcurrency;
      return (await state.wait(state.provider.list(path))).map((entry) => entry.path);
    }, path);
  }
  for (const [name, oldMode, newMode] of [
    ["signals", "signal", "signal"],
    ["plain-signal", "plain", "signal"],
    ["signal-plain", "signal", "plain"],
    ["progress-plain", "progress", "plain"],
  ]) {
    const path = `/${name}/`;
    await create(name);
    await start(oldMode);
    await waitForRequests(path, 1);
    await start(newMode);
    await waitForRequests(path, 2);
    respond(path, 1, "NEW");
    assert.deepEqual(await result(1), { ok: true, paths: ["NEW.txt"] });
    respond(path, 0, "OLD");
    assert.deepEqual(await result(0), { ok: true, paths: ["OLD.txt"] });
    assert.deepEqual(await cached(), ["NEW.txt"]);
    const text = await page.evaluate(async () => {
      const store = new HttpConcurrencyTest.ProjectFileStore(globalThis.httpConcurrency.provider, () => false);
      const data = await globalThis.httpConcurrency.wait(store.readFile("NEW.txt"));
      return data ? new TextDecoder().decode(data) : null;
    });
    assert.equal(text, "present");
    assert.equal(pending.get(path).length, 2);
  }

  for (const oldMode of ["plain", "signal"]) {
    const name = `invalidate-${oldMode}`;
    const path = `/${name}/`;
    await create(name);
    await start(oldMode);
    await waitForRequests(path, 1);
    await page.evaluate(() => globalThis.httpConcurrency.provider.invalidate());
    await start(oldMode === "plain" ? "signal" : "plain");
    await waitForRequests(path, 2);
    respond(path, 1, "NEW");
    assert.deepEqual(await result(1), { ok: true, paths: ["NEW.txt"] });
    respond(path, 0, "OLD");
    assert.deepEqual(await result(0), { ok: true, paths: ["OLD.txt"] });
    assert.deepEqual(await cached(), ["NEW.txt"]);
  }

  for (const failure of ["abort", "error"]) {
    const name = `newer-${failure}`;
    const path = `/${name}/`;
    await create(name);
    await start("signal");
    await waitForRequests(path, 1);
    await start("signal");
    await waitForRequests(path, 2);
    if (failure === "abort") {
      await page.evaluate(() => globalThis.httpConcurrency.controllers[1].abort());
      assert.equal((await result(1)).name, "AbortError");
    } else {
      respond(path, 1, "ignored", 503);
      assert.match((await result(1)).message, /HTTP 503/);
    }
    respond(path, 0, "OLD");
    assert.deepEqual(await result(0), { ok: true, paths: ["OLD.txt"] });
    assert.deepEqual(await cached(), ["OLD.txt"]);
  }

  await create("older-error");
  await start("plain");
  await waitForRequests("/older-error/", 1);
  await start("signal");
  await waitForRequests("/older-error/", 2);
  respond("/older-error/", 1, "NEW");
  assert.deepEqual(await result(1), { ok: true, paths: ["NEW.txt"] });
  respond("/older-error/", 0, "ignored", 503);
  assert.match((await result(0)).message, /HTTP 503/);
  assert.deepEqual(await cached(), ["NEW.txt"]);

  await create("deduplicated");
  await start("plain");
  await waitForRequests("/deduplicated/", 1);
  await start("plain");
  respond("/deduplicated/", 0, "NEW");
  assert.deepEqual(await result(0), { ok: true, paths: ["NEW.txt"] });
  assert.deepEqual(await result(1), { ok: true, paths: ["NEW.txt"] });
  assert.equal(pending.get("/deduplicated/").length, 1);

  await create("separate-paths");
  await start("signal", "a");
  await waitForRequests("/separate-paths/a/", 1);
  await start("signal", "b");
  await waitForRequests("/separate-paths/b/", 1);
  respond("/separate-paths/b/", 0, "NEW");
  respond("/separate-paths/a/", 0, "OLD");
  assert.deepEqual(await result(0), { ok: true, paths: ["a/OLD.txt"] });
  assert.deepEqual(await result(1), { ok: true, paths: ["b/NEW.txt"] });
  assert.deepEqual(await cached("a"), ["a/OLD.txt"]);
  assert.deepEqual(await cached("b"), ["b/NEW.txt"]);
} finally {
  await browser?.close();
  for (const responses of pending.values()) for (const response of responses) if (!response.writableEnded) response.destroy();
  await new Promise((resolve) => server.close(resolve));
}
console.log("HTTP directory publication order ok");
