import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
let releaseHeldRevision;
try {
  const page = await browser.newPage();
  let revision = 1;
  let inventoryRevision = 1;
  let resourceRevision = 1;
  let message = "old";
  let newSourceMessage = "v1";
  let newSourceRace = false;
  let newSourceRaceFlipped = false;
  let resolveLatest;
  let resolveFencedRevision;
  let sourceGets = 0;
  let newSourceGets = 0;
  const newSourceVersions = [];
  const latestServed = new Promise((resolve) => { resolveLatest = resolve; });
  const fencedRevisionServed = new Promise((resolve) => { resolveFencedRevision = resolve; });
  const requests = [];
  let holdRevision = false;
  let revisionHeld = false;
  let markRevisionHeld;
  const heldRevision = new Promise(resolve => { markRevisionHeld = resolve; });
  await page.route("https://era.test/game/**", async (route) => {
    const request = route.request();
    requests.push(`${request.method()} ${request.url()}`);
    const url = new URL(request.url());
    if (holdRevision && !revisionHeld && url.pathname.endsWith("/ERB/MAIN.ERB")
      && (request.method() === "HEAD" || request.method() === "GET")) {
      revisionHeld = true;
      markRevisionHeld();
      await new Promise(resolve => { releaseHeldRevision = resolve; });
    }
    if (request.method() === "PROPFIND") {
      await route.fulfill({ status: 405 });
      return;
    }
    if (request.method() === "HEAD" && url.pathname.endsWith("/ERB/MAIN.ERB")) {
      if (revision === 4) resolveFencedRevision();
      await route.fulfill({
        status: 200,
        headers: {
          etag: `\"${revision}\"`,
          "content-length": "48",
          "access-control-expose-headers": "etag, content-length",
        },
      });
      return;
    }
    if (url.pathname === "/game/") {
      const resources = inventoryRevision >= 2 ? '<a href="resources/">resources</a>' : "";
      await route.fulfill({ status: 200, contentType: "text/html", body: `<a href="ERB/">ERB</a>${resources}` });
      return;
    }
    if (url.pathname === "/game/ERB/") {
      const extra = inventoryRevision >= 2 ? '<a href="NEW.ERB">NEW</a>' : "";
      await route.fulfill({ status: 200, contentType: "text/html", body: `<a href="MAIN.ERB">MAIN</a>${extra}` });
      return;
    }
    if (url.pathname === "/game/resources/") {
      await route.fulfill({ status: 200, contentType: "text/html", body: '<a href="sprite.png">sprite</a>' });
      return;
    }
    if (url.pathname === "/game/resources/sprite.png") {
      await route.fulfill({
        status: 200,
        contentType: "image/png",
        body: Buffer.from(`resource-${resourceRevision}`),
      });
      return;
    }
    if (url.pathname === "/game/ERB/MAIN.ERB") {
      sourceGets += 1;
      const bodyMessage = message;
      if (revision === 4) resolveFencedRevision();
      await route.fulfill({
        status: 200,
        body: `@SYSTEM_TITLE\nINPUT\nPRINTL \"${bodyMessage}\"\nINPUT\nRETURN\n`,
      });
      if (revision === 2) {
        revision = 3;
        message = "latest";
      } else if (bodyMessage === "latest") resolveLatest();
      return;
    }
    if (url.pathname === "/game/ERB/NEW.ERB") {
      newSourceGets += 1;
      const bodyMessage = newSourceMessage;
      newSourceVersions.push(bodyMessage);
      await route.fulfill({ status: 200, body: `; candidate-${bodyMessage}\n@NEW\nRETURN\n` });
      if (newSourceRace && !newSourceRaceFlipped) {
        newSourceRaceFlipped = true;
        newSourceMessage = "v2";
      }
      return;
    }
    await route.fulfill({ status: 404 });
  });
  await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
  await page.locator("#select-mode-url").click();
  await page.locator("#source-url").fill("https://era.test/game/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  assert.equal(sourceGets, 2, "unchanged initial sources need one scan and one verification, not a rebuild");
  await page.waitForFunction(() => document.querySelector("#hot-reload-toggle")?.hidden === false);
  await page.locator("#quick-save").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.startsWith("Quick saved"));

  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload-poll").fill("1");
  await page.locator("#setting-hot-reload").check();
  await page.locator("#open-settings").click();
  await page.evaluate(() => {
    const original = Worker.prototype.postMessage;
    globalThis.newSourceCompiledVersions = [];
    globalThis.reloadAttempts = 0;
    globalThis.restoreCompileObserver = () => { Worker.prototype.postMessage = original; };
    Worker.prototype.postMessage = function(message, transfer) {
      if (message?.packet instanceof ArrayBuffer &&
        /reload(?:Streamed|Artifact)/u.test(new TextDecoder().decode(message.packet))) globalThis.reloadAttempts += 1;
      const chunks = message?.type === "compileSourceBatch" ? message.chunks
        : message?.type === "compileSourceChunk" ? [message] : [];
      for (const chunk of chunks) {
        const text = new TextDecoder("utf-16le").decode(chunk.data);
        const version = /; candidate-(v[12])/u.exec(text)?.[1];
        if (version) globalThis.newSourceCompiledVersions.push(version);
      }
      return original.call(this, message, transfer);
    };
  });
  inventoryRevision = 2;
  resourceRevision = 2;
  newSourceRace = true;
  try {
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.startsWith("Hot reload requires restart:"), null, { timeout: 10_000 });
  } catch (error) {
    const state = await page.evaluate(() => ({
      status: document.querySelector("#status")?.textContent,
      notice: document.querySelector("#status")?.dataset.notice,
    }));
    throw new Error(`new-source reload: ${JSON.stringify({ ...state, newSourceVersions, requests: requests.slice(-20) })}`, { cause: error });
  }
  assert.equal(newSourceRaceFlipped, true, "new source did not change between build and verification");
  assert.deepEqual(newSourceVersions.slice(0, 2), ["v1", "v2"], "new source race did not serve both revisions");
  const compiledVersions = await page.evaluate(() => globalThis.newSourceCompiledVersions);
  assert.ok(compiledVersions.length > 0, "new source never reached the compiler");
  assert.ok(compiledVersions.every(version => version === "v2"), `stale source reached the compiler: ${compiledVersions}`);
  const rejectedAttempts = await page.evaluate(() => globalThis.reloadAttempts);
  await page.waitForTimeout(2_200);
  assert.equal(await page.evaluate(() => globalThis.reloadAttempts), rejectedAttempts,
    "an unchanged rejected revision must not be retried on subsequent polls");
  await page.evaluate(() => globalThis.restoreCompileObserver());
  newSourceRace = false;
  assert.ok(newSourceGets > 0, "inventory changes must trigger a source rebuild alongside resource changes");
  inventoryRevision = 1;
  resourceRevision = 1;
  revision = 2;
  message = "new";
  try {
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hot reload applied", null, { timeout: 10_000 });
  } catch (error) {
    const state = await page.evaluate(() => ({
      checked: document.querySelector("#setting-hot-reload")?.checked,
      button: document.querySelector("#hot-reload-toggle")?.textContent,
      hidden: document.querySelector("#hot-reload-toggle")?.hidden,
      notice: document.querySelector("#status")?.dataset.notice,
      title: document.querySelector("#status")?.title,
    }));
    throw new Error(`watcher status: ${await page.locator("#status").textContent()} ${JSON.stringify(state)} ${requests.join(" | ")}`, { cause: error });
  }
  await Promise.race([
    latestServed,
    new Promise((_, reject) => setTimeout(() => reject(new Error("latest hot reload revision was lost")), 10_000)),
  ]);
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hot reload applied");
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent?.includes("latest"));
  assert.doesNotMatch(await page.locator("#console").textContent(), /old/);

  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  await page.locator("#editor-replay-record").click();
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Recording"));
  await page.locator("#command-input").fill("0");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
  const replayDownload = page.waitForEvent("download");
  await page.locator("#editor-replay-export").click();
  const replayPath = await (await replayDownload).path();
  assert.ok(replayPath);

  await page.evaluate(() => {
    const original = File.prototype.arrayBuffer;
    let delayed = false;
    File.prototype.arrayBuffer = function() {
      if (delayed) return original.call(this);
      delayed = true;
      return new Promise((resolve) => {
        globalThis.releaseReplayImport = () => resolve(original.call(this));
        globalThis.replayImportPending = true;
      });
    };
  });
  await page.locator("#editor-replay-file").setInputFiles(replayPath);
  await page.waitForFunction(() => globalThis.replayImportPending === true);
  await page.waitForFunction(() => document.querySelector("#editor-replay-status")?.textContent?.startsWith("Replaying"));
  assert.equal(await page.locator("#editor-replay-record").isDisabled(), true);
  assert.equal(await page.locator("#editor-replay-export").isDisabled(), true);
  assert.equal(await page.locator("#editor-replay-import").isDisabled(), true);
  await page.evaluate(() => {
    const runtimeStatus = document.querySelector("#status");
    globalThis.runtimeStatuses = [];
    new MutationObserver((records) => {
      for (const record of records) {
        for (const node of record.addedNodes) {
          globalThis.runtimeStatuses.push(node.textContent ?? "");
        }
        if (record.oldValue) globalThis.runtimeStatuses.push(record.oldValue);
        if (runtimeStatus?.dataset.notice) {
          globalThis.runtimeStatuses.push(runtimeStatus.dataset.notice);
        }
      }
    }).observe(runtimeStatus, {
      attributes: true,
      attributeFilter: ["data-notice"],
      attributeOldValue: true,
      childList: true,
      subtree: true,
      characterData: true,
    });
  });
  assert.equal(await page.locator("#quick-load").isDisabled(), true,
    "quick load must stay disabled while replay import holds the runtime barrier");
  await page.locator("#quick-load").dispatchEvent("click");
  await page.waitForTimeout(100);
  assert.equal(await page.locator("#quick-load").isDisabled(), true);
  assert.equal(
    await page.locator("#status").getAttribute("data-notice"),
    null,
    "quick load ran while replay import held the runtime barrier",
  );
  const blockedSourceGets = sourceGets;
  revision = 4;
  message = "fenced";
  await new Promise((resolve) => setTimeout(resolve, 1_500));
  assert.equal(sourceGets, blockedSourceGets, "hot reload rebuilt during replay import");

  await page.evaluate(() => {
    const status = document.querySelector("#editor-replay-status");
    globalThis.replayStatuses = [];
    new MutationObserver((records) => {
      for (const record of records) {
        for (const node of record.addedNodes) {
          globalThis.replayStatuses.push(node.textContent ?? "");
        }
        if (record.type === "characterData") {
          globalThis.replayStatuses.push(record.target.textContent ?? "");
        }
      }
    }).observe(status, { childList: true, subtree: true, characterData: true });
  });
  await page.evaluate(() => globalThis.releaseReplayImport());
  await page.waitForFunction(() => !document.querySelector("#quick-load")?.disabled);
  assert.equal(
    await page.evaluate(() => globalThis.runtimeStatuses.some((value) => value.startsWith("Quick load failed: snapshot belongs to a different compiled program"))),
    false,
    `quick load was queued during replay import: ${await page.evaluate(() => JSON.stringify(globalThis.runtimeStatuses))}`,
  );
  assert.equal(
    await page.evaluate(() => globalThis.replayStatuses.includes("Replay completed without divergence.")),
    true,
  );
  assert.equal(await page.locator("#editor-replay-record").isEnabled(), true);
  assert.equal(await page.locator("#editor-replay-export").isDisabled(), true);
  assert.equal(await page.locator("#editor-replay-import").isEnabled(), true);
  await Promise.race([
    fencedRevisionServed,
    new Promise((_, reject) => setTimeout(() => reject(new Error("hot reload did not resume after replay import")), 5_000)),
  ]);
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hot reload applied", null, { timeout: 10_000 });
  await page.locator("#open-editor").click();
  holdRevision = true;
  let heldTimer;
  try {
    await Promise.race([heldRevision,
      new Promise((_, reject) => { heldTimer = setTimeout(() => reject(new Error("revision read did not start")), 10_000); })]);
  } finally { clearTimeout(heldTimer); }
  await page.evaluate(() => {
    const source = "@SYSTEM_TITLE\nPRINTL replacement-ready\nINPUT\nRETURN\n";
    const file = { kind: "file", name: "MAIN.ERB",
      async getFile() { return new File([source], this.name, { lastModified: 1 }); } };
    window.showDirectoryPicker = async () => ({
      kind: "directory", name: "reload-replacement",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException(name, "NotFoundError");
      },
      async getDirectoryHandle(name) { throw new DOMException(name, "NotFoundError"); },
      async *entries() { yield [file.name, file]; },
    });
  });
  await page.locator("#toolbar-select").click();
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  try {
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input"
      && document.querySelector("#console")?.textContent.includes("replacement-ready"));
  } catch (error) {
    const state = await page.evaluate(() => ({
      status: document.querySelector("#status")?.textContent,
      notice: document.querySelector("#status")?.dataset.notice,
      console: document.querySelector("#console")?.textContent,
      appState: document.querySelector(".app")?.dataset.state,
      appClass: document.querySelector(".app")?.className,
      selectionHidden: document.querySelector("#project-select")?.hidden,
    }));
    throw new Error(`replacement state: ${JSON.stringify(state)}`, { cause: error });
  }
  assert.equal(typeof releaseHeldRevision, "function",
    "replacement must finish without waiting for the old revision read");
  releaseHeldRevision();
  await page.close();
  await verifyEditorReload(browser);
  await verifyContinuationRetry(browser);
} finally {
  releaseHeldRevision?.();
  await browser.close();
}

console.log("hot reload watcher ok");

async function verifyContinuationRetry(browser) {
  const page = await browser.newPage();
  const original = "#DIM STATE\n@SYSTEM_TITLE\nCALL FIRST\nCALL SECOND\nRETURN\n@FIRST\nSTATE = 7\nINPUT\nRETURN\n@SECOND\nINPUT\nPRINTL old-value\nRETURN\n";
  const candidate = original.replace("STATE = 7\n", "STATE = 7\nPRINTL inserted\n")
    .replace("PRINTL old-value", "PRINTL new-value");
  let changed = false;
  try {
    await page.route("https://reload.test/project/**", async route => {
      const request = route.request();
      const url = new URL(request.url());
      if (request.method() === "PROPFIND") return route.fulfill({ status: 405 });
      if (url.pathname === "/project/") {
        return route.fulfill({ contentType: "text/html", body: '<a href="ERB/">ERB</a>' });
      }
      if (url.pathname === "/project/ERB/") {
        return route.fulfill({ contentType: "text/html", body: '<a href="MAIN.ERB">MAIN</a>' });
      }
      if (url.pathname !== "/project/ERB/MAIN.ERB") return route.fulfill({ status: 404 });
      const body = changed ? candidate : original;
      return route.fulfill({
        body: request.method() === "HEAD" ? "" : body,
        headers: {
          etag: changed ? '"2"' : '"1"',
          "content-length": String(Buffer.byteLength(body)),
          "access-control-expose-headers": "etag, content-length",
        },
      });
    });
    await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await page.locator("#select-mode-url").click();
    await page.locator("#source-url").fill("https://reload.test/project/");
    await page.locator("#select-url-form").evaluate(form => form.requestSubmit());
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    const generation = await page.locator("#status").getAttribute("data-input-generation");
    await page.locator("#open-settings").click();
    await page.locator("#setting-hot-reload-poll").fill("1");
    await page.locator("#setting-hot-reload").check();
    await page.locator("#open-settings").click();
    await page.evaluate(() => {
      const post = Worker.prototype.postMessage;
      globalThis.reloadAttempts = 0;
      Worker.prototype.postMessage = function(message, ...args) {
        if (message?.packet instanceof ArrayBuffer &&
          /reload(?:Streamed|Artifact)/u.test(new TextDecoder().decode(message.packet))) globalThis.reloadAttempts += 1;
        return post.call(this, message, ...args);
      };
    });
    changed = true;
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("cannot map the current program counter"));
    await page.waitForTimeout(2_200);
    assert.equal(await page.evaluate(() => globalThis.reloadAttempts), 1,
      "the same rejected continuation must not be retried on every poll");
    await page.locator("#command-input").fill("0");
    await page.locator("#input-line").evaluate(form => form.requestSubmit());
    await page.waitForFunction(generation => document.querySelector("#status")?.dataset.inputGeneration !== generation, generation);
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hot reload applied");
    assert.equal(await page.evaluate(() => globalThis.reloadAttempts), 2,
      "the same revision must be retried at a new continuation");
    await page.waitForTimeout(1_200);
    assert.equal(await page.evaluate(() => globalThis.reloadAttempts), 2);
    await page.locator("#command-input").fill("0");
    await page.locator("#input-line").evaluate(form => form.requestSubmit());
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
    assert.match(await page.locator("#console").textContent(), /new-value/u);
    assert.doesNotMatch(await page.locator("#console").textContent(), /old-value/u);
  } finally { await page.close(); }
}

async function verifyEditorReload(browser) {
  const source = new URL(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
  const html = source.protocol === "file:" ? await readFile(source) :
    Buffer.from(await (await fetch(source)).arrayBuffer());
  const server = createServer((_request, response) => {
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    response.end(html);
  });
  await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
  try {
    for (const mode of ["temporary", "persistent", "concurrent"]) {
      const page = await browser.newPage();
      try {
        await page.goto(`http://127.0.0.1:${server.address().port}/`);
        await page.evaluate(async mode => {
          const root = await (await navigator.storage.getDirectory()).getDirectoryHandle(mode, { create: true });
          const original = "@SYSTEM_TITLE\nINPUT\nPRINTL first\nINPUT\nRETURN\n";
          const main = await root.getFileHandle("MAIN.ERB", { create: true });
          const other = await root.getFileHandle("OTHER.ERB", { create: true });
          for (const [file, text] of [[main, original], [other, "@HELPER\nRETURN\n"]]) {
            const writer = await file.createWritable();
            await writer.write(text);
            await writer.close();
          }
          globalThis.showDirectoryPicker = async () => root;
          const state = globalThis.editorReloadProbe = { calls: [], main, original, external: false };
          const post = Worker.prototype.postMessage;
          Worker.prototype.postMessage = function(message, ...args) {
            if (message?.packet instanceof ArrayBuffer &&
              /reload(?:Streamed|Artifact)/u.test(new TextDecoder().decode(message.packet))) state.calls.push(performance.now());
            return post.call(this, message, ...args);
          };
          const close = FileSystemWritableFileStream.prototype.close;
          FileSystemWritableFileStream.prototype.close = async function(...args) {
            await close.apply(this, args);
            if (!state.external) return;
            state.external = false;
            const writer = await other.createWritable();
            await writer.write("@HELPER\nRETURN 7\n");
            await writer.close();
          };
        }, mode);
        await page.locator("#select-folder").click();
        await page.locator("#start-project").click();
        await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
        await page.waitForFunction(() => !document.querySelector("#hot-reload-toggle")?.hidden);
        await page.locator("#open-editor").click();
        await page.locator("#editor-tab-source-btn").click();
        if (mode !== "temporary") await page.locator("#editor-raw-source").check();
        await page.locator("#editor-source").fill("@SYSTEM_TITLE\nINPUT\nPRINTL second\nINPUT\nRETURN\n");
        if (mode === "concurrent") await page.evaluate(() => { editorReloadProbe.external = true; });
        await page.locator("#editor-source-save").click();
        await page.waitForFunction(() => /Saved to|Temporary edit applied/u.test(document.querySelector("#editor-status")?.textContent ?? ""));
        assert.equal(await page.locator("#status").textContent(), "Waiting input", mode);
        assert.equal(await page.evaluate(() => editorReloadProbe.calls.length), 1, mode);
        const stored = await page.evaluate(async () => (await editorReloadProbe.main.getFile()).text());
        assert.match(stored, mode === "temporary" ? /PRINTL first/u : /PRINTL second/u);
        await page.locator("#close-editor").click();
        await page.locator("#open-settings").click();
        await page.locator("#setting-hot-reload-poll").fill("1");
        await page.locator("#setting-hot-reload").check();
        await page.locator("#open-settings").click();
        if (mode === "concurrent") await page.waitForFunction(() => editorReloadProbe.calls.length === 2);
        await page.waitForTimeout(2_200);
        assert.equal(await page.evaluate(() => editorReloadProbe.calls.length), mode === "concurrent" ? 2 : 1,
          `${mode}: only unrelated external changes should trigger another reload`);
        await page.locator("#command-input").fill("7");
        await page.locator("#input-line").evaluate(form => form.requestSubmit());
        await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("second"));
      } finally { await page.close(); }
    }
  } finally { await new Promise(resolve => server.close(resolve)); }
}
