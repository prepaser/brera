import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { launchChromium } from "./lib/browser.mjs";

const html = await readFile("brera.html");
const server = createServer((_request, response) => response.writeHead(200, { "content-type": "text/html" }).end(html));
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
let session = "";
let held = false;
let lockCalls = 0;
let beginCalls = 0;
let releaseBegin;
const gate = new Promise(resolve => { releaseBegin = resolve; });
try {
  const page = await browser.newPage();
  await page.exposeFunction("playerBegin", async id => {
    beginCalls += 1;
    if (beginCalls === 2) await gate;
    session = id;
    held = false;
  });
  await page.exposeFunction("playerEnd", id => {
    if (session === id) { session = ""; held = false; }
  });
  await page.exposeFunction("playerLock", (_key, id) => {
    lockCalls += 1;
    if (id !== session || held) return "";
    held = true;
    return "token";
  });
  await page.addInitScript(() => {
    globalThis.__BRERA_LAUNCHER__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "test";
    const prefix = "brera.playerGeneration:";
    const generation = Number(globalThis.name.startsWith(prefix) ? globalThis.name.slice(prefix.length) : 0) + 1;
    globalThis.name = prefix + generation;
    globalThis.__BRERA_DESKTOP_PAGE_ID__ = `${generation}:${crypto.randomUUID()}`;
    globalThis.breraDesktopBeginPage = (...args) => playerBegin(...args);
    globalThis.breraDesktopEndPage = (...args) => playerEnd(...args);
    globalThis.breraDesktopTryLockQuickSave = (...args) => playerLock(...args);
  });
  await page.goto(`http://127.0.0.1:${server.address().port}`);
  const oldId = await page.evaluate(() => __BRERA_DESKTOP_PAGE_ID__);
  assert.equal(await page.evaluate(() => breraDesktopTryLockQuickSave("key", __BRERA_DESKTOP_PAGE_ID__, "test")), "token");
  await page.reload();
  const newId = await page.evaluate(() => __BRERA_DESKTOP_PAGE_ID__);
  assert.notEqual(newId, oldId);
  await page.waitForFunction(() => typeof breraDesktopTryLockQuickSave === "function");
  await page.evaluate(() => {
    globalThis.playerLockResult = breraDesktopTryLockQuickSave("key", __BRERA_DESKTOP_PAGE_ID__, "test");
  });
  await page.waitForTimeout(100);
  assert.equal(lockCalls, 1, "the new page must await its session before requesting a lock");
  releaseBegin();
  assert.equal(await page.evaluate(() => playerLockResult), "token");
  assert.equal(lockCalls, 2);
  assert.equal(session, newId);
  await page.close();

  const blocked = await browser.newPage();
  await blocked.addInitScript(() => {
    globalThis.__BRERA_LAUNCHER__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "test";
    Object.defineProperty(globalThis, "sessionStorage", {
      configurable: true,
      value: {
        getItem() { throw new DOMException("session storage blocked", "SecurityError"); },
        setItem() { throw new DOMException("session storage blocked", "SecurityError"); },
      },
    });
    const prefix = "brera.playerGeneration:";
    const generation = Number(globalThis.name.startsWith(prefix) ? globalThis.name.slice(prefix.length) : 0) + 1;
    globalThis.name = prefix + generation;
    globalThis.__BRERA_DESKTOP_PAGE_ID__ = `${generation}:${crypto.randomUUID()}`;
    globalThis.__BRERA_RESTART_CONTEXT__ = { project: { kind: "player" }, extension: null, restarted: true };
    globalThis.breraDesktopBeginPage = async () => {};
    globalThis.breraDesktopEndPage = async () => {};
    globalThis.breraDesktopTryLockQuickSave = async () => "token";
  });
  await blocked.goto(`http://127.0.0.1:${server.address().port}`);
  await blocked.waitForFunction(() => document.querySelector("#status")?.textContent.includes("Cannot consume restart context"));
  const blockedId = await blocked.evaluate(() => __BRERA_DESKTOP_PAGE_ID__);
  assert.equal(await blocked.evaluate(() => breraDesktopTryLockQuickSave("key", __BRERA_DESKTOP_PAGE_ID__, "test")), "token");
  await blocked.reload();
  const nextBlockedId = await blocked.evaluate(() => __BRERA_DESKTOP_PAGE_ID__);
  assert.equal(Number(nextBlockedId.split(":")[0]), Number(blockedId.split(":")[0]) + 1);
  assert.equal(await blocked.evaluate(() => breraDesktopTryLockQuickSave("key", __BRERA_DESKTOP_PAGE_ID__, "test")), "token");
  await blocked.close();
} finally {
  releaseBegin();
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
console.log("player quick reload browser ok");
