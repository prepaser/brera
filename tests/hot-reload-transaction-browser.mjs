import assert from "node:assert/strict";
import { build, stop } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

const { outputFiles } = await build({
  stdin: {
    contents: 'export { createRuntimeController, pauseRuntimeForSelection, runtimeInputTimeoutRemaining } from "./web/runtime/controller.ts"; export { encodePacket, decodePacket } from "./web/runtime/protocol.ts";',
    resolveDir: process.cwd(),
    sourcefile: "hot-reload-transaction-entry.ts",
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "BreraReloadTransactionTest",
  platform: "browser",
  define: { __BRERA_CORE_HASH__: '"reload-transaction-test"' },
});
stop();
const browser = await launchChromium();
const html = process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href;

async function nestedSelectionPause() {
  const page = await browser.newPage();
  try {
    await page.goto(html);
    await page.addScriptTag({ content: outputFiles[0].text });
    const values = await page.evaluate(async () => {
      const api = BreraReloadTransactionTest;
      const runtime = api.createRuntimeController();
      await runtime.load({ profile: "emuEe", sources: [{ path: "MAIN.ERB", layer: 0, text: "@SYSTEM_TITLE\nTINPUT 10000,7\nRETURN\n" }] });
      await runtime.start();
      let now = performance.now();
      const original = Object.getOwnPropertyDescriptor(performance, "now");
      Object.defineProperty(performance, "now", { configurable: true, value: () => now });
      try {
        const before = api.runtimeInputTimeoutRemaining(runtime);
        const transaction = api.pauseRuntimeForSelection(runtime);
        await transaction.ready;
        transaction.advanceTimeout();
        now += 1_000;
        const advancing = api.runtimeInputTimeoutRemaining(runtime);
        transaction.freezeTimeout();
        now += 2_000;
        const compiling = api.runtimeInputTimeoutRemaining(runtime);
        transaction.advanceTimeout();
        const selection = api.pauseRuntimeForSelection(runtime);
        await selection.ready;
        now += 3_000;
        const frozen = api.runtimeInputTimeoutRemaining(runtime);
        await selection.resume();
        now += 500;
        const resumed = api.runtimeInputTimeoutRemaining(runtime);
        await transaction.resume();
        const released = api.runtimeInputTimeoutRemaining(runtime);
        return { before, advancing, compiling, frozen, resumed, released };
      } finally {
        if (original) Object.defineProperty(performance, "now", original);
        else delete performance.now;
        runtime.dispose();
      }
    });
    for (const value of Object.values(values)) assert.equal(typeof value, "number");
    assert.ok(Math.abs(values.before - values.advancing - 1_000) < 10, JSON.stringify(values));
    assert.ok(Math.abs(values.advancing - values.compiling) < 10, JSON.stringify(values));
    assert.ok(Math.abs(values.advancing - values.frozen) < 10, JSON.stringify(values));
    assert.ok(Math.abs(values.frozen - values.resumed - 500) < 10, JSON.stringify(values));
    assert.ok(Math.abs(values.resumed - values.released) < 10, JSON.stringify(values));
  } finally {
    await page.close();
  }
}

async function watcher(mode) {
  const page = await browser.newPage();
  let revision = 1;
  try {
    await page.route("https://era.test/game/**", async (route) => {
      const request = route.request();
      const path = new URL(request.url()).pathname;
      if (request.method() === "PROPFIND") return route.fulfill({ status: 405 });
      if (request.method() === "HEAD" && path.endsWith("MAIN.ERB")) {
        return route.fulfill({ status: 200, headers: { etag: `"${revision}"`, "access-control-expose-headers": "etag" } });
      }
      if (path === "/game/") return route.fulfill({ status: 200, body: '<a href="ERB/">ERB</a>' });
      if (path === "/game/ERB/") return route.fulfill({ status: 200, body: '<a href="MAIN.ERB">MAIN</a>' });
      if (path.endsWith("MAIN.ERB")) {
        const timeout = mode === "acceptedCancel" ? 20000 : 6000;
        const spin = mode.startsWith("beforeCommit") ? 'LOCAL = ASYNC("SPIN")\n' : "";
        const task = mode.startsWith("beforeCommit") ? "@SPIN()\n#FUNCTION\nWHILE 1\nWEND\nRETURNF 0\n" : "";
        return route.fulfill({ status: 200, body: `@SYSTEM_TITLE\n${spin}TINPUT ${timeout},7\nPRINTL version${revision}\nINPUT\nRETURN\n${task}` });
      }
      return route.fulfill({ status: 404 });
    });
    await page.goto(html);
    await page.addScriptTag({ content: outputFiles[0].text });
    await page.locator("#select-mode-url").click();
    await page.locator("#source-url").fill("https://era.test/game/");
    await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    await page.evaluate(({ holdCheckpoint, holdAccepted, holdArtifact }) => {
      const post = Worker.prototype.postMessage;
      const probe = globalThis.reloadTransactionProbe = { armed: true, held: false, initialized: false, release: null, rejectRollback: false, rejected: 0, workerCommitted: false, cacheWaiting: false, hasArtifact: false, error: null };
      const transaction = IDBDatabase.prototype.transaction;
      IDBDatabase.prototype.transaction = function(names, ...args) {
        const stores = typeof names === "string" ? [names] : Array.from(names);
        if (this.name === "brera-compile-artifacts" && probe.workerCommitted && stores.includes("programs")) probe.cacheWaiting = true;
        return transaction.call(this, names, ...args);
      };
      Worker.prototype.postMessage = function(message, transfer) {
        if (!(message?.packet instanceof ArrayBuffer)) return post.call(this, message, transfer);
        const request = BreraReloadTransactionTest.decodePacket(new Uint8Array(message.packet)).request;
        if (holdArtifact && probe.armed && (request.type === "reloadStreamed" || request.type === "reloadArtifact")) {
          probe.armed = false;
          const worker = this;
          const receive = worker.onmessage;
          worker.onmessage = function(event) {
            if (event.data?.packet instanceof ArrayBuffer) {
              const response = BreraReloadTransactionTest.decodePacket(new Uint8Array(event.data.packet));
              if (response.type === "reloadPrepared") probe.hasArtifact = response.artifact instanceof Uint8Array;
              if (response.type === "reloadCommitted") probe.workerCommitted = true;
            }
            return receive.call(this, event);
          };
          const open = indexedDB.open("brera-compile-artifacts", 1);
          open.onerror = () => { probe.error = String(open.error); };
          open.onsuccess = () => {
            const db = open.result;
            const tx = db.transaction("programs", "readwrite");
            const store = tx.objectStore("programs");
            let held = true;
            probe.release = () => { held = false; };
            tx.oncomplete = () => db.close();
            tx.onerror = () => { probe.error = String(tx.error); db.close(); };
            const keepAlive = (first = false) => {
              const next = store.get("reload-transaction-hold");
              next.onsuccess = () => {
                if (first) {
                  probe.held = true;
                  post.call(worker, message, transfer);
                }
                if (held) keepAlive();
              };
            };
            keepAlive(true);
          };
          return;
        }
        if (request.type === "initializeHostVariables" && holdAccepted) probe.initialized = true;
        const shouldHold = holdAccepted ? probe.initialized && request.type === "inspect" :
          request.type === (holdCheckpoint ? "taskRun" : "initializeHostVariables");
        if (shouldHold && probe.armed) {
          probe.armed = false;
          probe.held = true;
          probe.release = () => post.call(this, message, transfer);
          return;
        }
        if (probe.rejectRollback && request.type === "reloadAbort") {
          probe.rejected += 1;
          const bytes = BreraReloadTransactionTest.encodePacket({ type: "error", message: "injected rollback failure" });
          queueMicrotask(() => this.onmessage(new MessageEvent("message", { data: { id: message.id, packet: bytes.slice().buffer } })));
          return;
        }
        return post.call(this, message, transfer);
      };
    }, { holdCheckpoint: mode.startsWith("beforeCommit"), holdAccepted: mode === "acceptedCancel", holdArtifact: mode === "artifactCancel" });
    await page.locator("#open-settings").click();
    if (mode === "acceptedCancel") await page.locator("#setting-rolling-replay").check();
    await page.locator("#setting-hot-reload-poll").fill("1");
    await page.locator("#setting-hot-reload").check();
    await page.locator("#open-settings").click();
    revision = 2;
    await page.waitForFunction(() => globalThis.reloadTransactionProbe.held, null, { timeout: 30_000 });
    await page.waitForFunction(() => document.querySelector("#hot-reload-toggle")?.disabled, null, { timeout: 30_000 });
    if (mode === "artifactCancel") {
      await page.waitForFunction(() => {
        const probe = globalThis.reloadTransactionProbe;
        return probe.error || (probe.workerCommitted && probe.cacheWaiting);
      }, null, { timeout: 30_000 });
      const probe = await page.evaluate(() => ({
        error: globalThis.reloadTransactionProbe.error,
        hasArtifact: globalThis.reloadTransactionProbe.hasArtifact,
      }));
      assert.equal(probe.error, null);
      assert.equal(probe.hasArtifact, true, "fixture did not reach artifact persistence");
    }
    if (mode !== "failure" && mode !== "beforeCommit" && mode !== "acceptedCancel") await page.waitForTimeout(6_500);
    if (mode !== "accept") {
      await page.locator("#open-settings").click();
      await page.locator("#setting-hot-reload").uncheck();
      await page.locator("#open-settings").click();
      assert.equal(await page.locator("#command-input").isDisabled(), true);
      assert.equal(await page.locator("#quick-save").isDisabled(), true);
      assert.equal(await page.locator("#quick-load").isDisabled(), true);
    }
    await page.evaluate((rejectRollback) => {
      const probe = globalThis.reloadTransactionProbe;
      probe.rejectRollback = rejectRollback;
      probe.release();
    }, mode === "failure");
    if (mode === "failure") {
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.fault && JSON.parse(document.querySelector("#status").dataset.fault).code === "E_HOT_RELOAD_ROLLBACK", null, { timeout: 10_000 });
      assert.ok(await page.evaluate(() => globalThis.reloadTransactionProbe.rejected > 0));
      assert.match(await page.locator("#status").textContent(), /injected rollback failure/);
      assert.equal(JSON.parse(await page.locator("#status").getAttribute("data-fault")).code, "E_HOT_RELOAD_ROLLBACK");
      return;
    }
    if (mode === "acceptedCancel") {
      await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input", null, { timeout: 10_000 });
      await page.locator("#open-editor").click();
      await page.locator("#editor-tab-source-btn").click();
      await page.waitForFunction(() => document.querySelector("#editor-source")?.value.includes("version2"));
      await page.locator("#editor-tab-diagnostics-btn").click();
      let status = "";
      for (let attempt = 0; attempt < 50 && !status.startsWith("Exported "); attempt += 1) {
        await page.locator("#editor-replay-recent").click();
        await page.waitForTimeout(100);
        status = await page.locator("#editor-replay-status").textContent() ?? "";
      }
      assert.match(status, /^Exported /u, "rolling replay did not restart after an accepted reload");
      await page.locator("#close-editor").click();
      await page.locator("#command-input").fill("1");
      await page.locator("#input-line").evaluate((form) => form.requestSubmit());
      await page.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("version2"));
      return;
    }
    if (mode === "beforeCommit") {
      await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input", null, { timeout: 3_000 });
      await page.locator("#command-input").fill("1");
      await page.locator("#input-line").evaluate((form) => form.requestSubmit());
    }
    const expected = mode === "accept" ? "version2" : "version1";
    try {
      await page.waitForFunction((value) => document.querySelector("#console")?.textContent?.includes(value), expected, { timeout: 2_500 });
    } catch (error) {
      const observed = await page.evaluate(() => ({
        status: document.querySelector("#status")?.textContent,
        version1: document.querySelector("#console")?.textContent?.includes("version1"),
        version2: document.querySelector("#console")?.textContent?.includes("version2"),
      }));
      throw new Error(`${mode}: timed input did not resume with ${expected}: ${JSON.stringify(observed)}`, { cause: error });
    }
    const output = await page.locator("#console").textContent();
    assert.doesNotMatch(output, mode === "accept" ? /version1/u : /version2/u);
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    await page.locator("#open-editor").click();
    await page.locator("#editor-tab-source-btn").click();
    await page.waitForFunction((value) => document.querySelector("#editor-source")?.value.includes(value), expected);
    assert.match(await page.locator("#editor-source").inputValue(), new RegExp(expected));
  } finally {
    await page.close();
  }
}

try {
  await nestedSelectionPause();
  for (const mode of ["beforeCommit", "beforeCommitTimeout", "cancel", "accept", "failure", "acceptedCancel", "artifactCancel"]) await watcher(mode);
} finally {
  await browser.close();
}
console.log("hot reload transaction ok");
