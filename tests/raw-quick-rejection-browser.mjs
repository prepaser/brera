import assert from "node:assert/strict";
import { decode, encode } from "@msgpack/msgpack";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  const page = await browser.newPage({ viewport: { width: 1100, height: 700 } });
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const file = {
      kind: "file",
      name: "TEST.ERB",
      async getFile() {
        return new File([
          '@SYSTEM_TITLE\nPRINTBUTTON "Fault", 9\nPRINTL\nPRINTBUTTON "Pick", 1\nINPUT\nIF RESULT == 9\nTHROW test fault\nENDIF\nPRINTL after\nRETURN\n',
        ], "TEST.ERB");
      },
    };
    const root = {
      kind: "directory",
      name: "raw-quick-rejection",
      async getFileHandle(name) {
        if (name === file.name) return file;
        throw new DOMException(`${name} not found`, "NotFoundError");
      },
      async getDirectoryHandle() {
        throw new DOMException("missing", "NotFoundError");
      },
      async *entries() {
        yield [file.name, file];
      },
    };
    globalThis.showDirectoryPicker = async () => root;
  });
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  await page.locator("#open-settings").click();
  await page.locator("#setting-quick-save-mode").selectOption("browser");
  await page.locator("#open-settings").click();

  await page.evaluate(() => {
    const put = IDBObjectStore.prototype.put;
    globalThis.__rawQuickCapture = { data: null, key: null };
    IDBObjectStore.prototype.put = function (...args) {
      if (this.name === "quick-saves" && args[0] instanceof Uint8Array && args[0].byteLength > 100) {
        globalThis.__rawQuickCapture.data = args[0].slice();
        globalThis.__rawQuickCapture.key = args[1];
      }
      return put.apply(this, args);
    };
  });
  await page.locator("#quick-save").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Quick saved"));
  const captured = await page.evaluate(() => globalThis.__rawQuickCapture);
  assert.ok(captured?.data instanceof Uint8Array, "captured continuation");
  assert.equal(typeof captured.key, "string");
  const envelope = decode(captured.data);
  assert.equal(envelope.kind, "brera-quick-continuation");
  assert.equal(envelope.version, 1);
  assert.match(envelope.scope, /^[a-f0-9]{64}$/);

  await putQuick(page, captured.key, encode({ ...envelope, scope: "f".repeat(64) }));
  const beforeScopeMismatch = await page.locator("#console").innerText();
  const scopeGeneration = await page.locator("#status").getAttribute("data-input-generation");
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent ===
    "Quick load failed: quick save belongs to a different project or extension. Select the original project and extensions.");
  assert.equal(await page.locator("#console").innerText(), beforeScopeMismatch, "scope rejection changed the console");
  assert.equal(await page.locator("#status").getAttribute("data-input-generation"), scopeGeneration, "scope rejection changed input generation");

  await putQuick(page, captured.key, envelope.runtime);
  const before = await page.locator("#console").innerText();
  const generation = await page.locator("#status").getAttribute("data-input-generation");
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent.startsWith(
    "Quick load failed: invalid quick continuation"));
  assert.match(await page.locator("#status").textContent(), /^Quick load failed: invalid quick continuation/);
  assert.equal(await page.locator("#console").innerText(), before, "raw rejection changed the console");
  assert.equal(await page.locator("#status").getAttribute("data-input-generation"), generation, "raw rejection changed input generation");

  await page.locator('button.console-choice:enabled[data-input="1"]').click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
  assert.match(await page.locator("#console").innerText(), /Pick\n1\nafter/);

  await putQuick(page, captured.key, captured.data);
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Quick loaded");

  const v1 = encode({
    kind: envelope.kind,
    version: 1,
    runtime: envelope.runtime,
    console: envelope.console,
    ...(envelope.fingerprint ? { fingerprint: envelope.fingerprint } : {}),
  });
  await putQuick(page, captured.key, v1);
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent.startsWith("Quick load failed: invalid quick continuation"));

  await page.locator('button.console-choice:enabled[data-input="9"]').click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent.startsWith("E_THROW:"));
  assert.equal(await page.locator(".app").getAttribute("data-state"), "faulted");
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  assert.equal(await page.locator("#quick-save").isDisabled(), true);
  assert.equal(await page.locator("#quick-load").isEnabled(), true);
  assert.equal(await page.locator("#status").getAttribute("data-input-generation"), null);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  assert.match(await page.locator("#editor-diagnostics-list").textContent(), /E_THROW test fault/);
  assert.match(await page.locator("#editor-diagnostics-list").textContent(), /TEST\.ERB:7/);
  await page.locator("#open-editor").click();

  await putQuick(page, captured.key, encode({ ...envelope, runtime: Uint8Array.of(0) }));
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent.startsWith("Quick load failed:"));
  assert.equal(await page.locator(".app").getAttribute("data-state"), "faulted");
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  assert.equal(await page.locator("button.console-choice:enabled").count(), 0);

  await putQuick(page, captured.key, captured.data);
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Quick loaded");
  assert.equal(await page.locator(".app").getAttribute("data-state"), "waiting");
  assert.equal(await page.locator("#quick-save").isEnabled(), true);
  await page.locator("#open-editor").click();
  await page.locator("#editor-tab-diagnostics-btn").click();
  assert.doesNotMatch(await page.locator("#editor-diagnostics-list").textContent(), /E_THROW/);
  await page.locator("#open-editor").click();
  await page.locator('button.console-choice:enabled[data-input="1"]').click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
  assert.match(await page.locator("#console").innerText(), /Pick\n1\nafter/);
} finally {
  await browser.close();
}

console.log("raw quick rejection browser ok");

async function putQuick(page, key, data) {
  await page.evaluate(({ key: target, data: value }) => new Promise((resolve, reject) => {
    const request = indexedDB.open("brera");
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const db = request.result;
      const transaction = db.transaction("quick-saves", "readwrite");
      transaction.oncomplete = () => { db.close(); resolve(); };
      transaction.onerror = () => { db.close(); reject(transaction.error); };
      transaction.objectStore("quick-saves").put(value, target);
    };
  }), { key, data });
}
