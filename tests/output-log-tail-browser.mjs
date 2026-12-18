import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";

import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
let server;
try {
  const html = await readFile(new URL("../brera.html", import.meta.url));
  server = createServer((_request, response) => {
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
    response.end(html);
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const htmlUrl = `http://127.0.0.1:${server.address().port}/`;
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(htmlUrl);
  await page.evaluate(async () => {
    const storage = await navigator.storage.getDirectory();
    const createProject = async (label) => {
      const directory = await storage.getDirectoryHandle(`output-tail-${label}-${crypto.randomUUID()}`, { create: true });
      const file = await directory.getFileHandle("TEST.ERB", { create: true });
      const writer = await file.createWritable();
      await writer.write(`@SYSTEM_TITLE\nOUTPUTLOG "${label}.log"\n${label === "a" ? "RETURN" : "INPUT\nRETURN"}\n`);
      await writer.close();
      return directory;
    };
    const roots = [await createProject("a"), await createProject("b")];
    let releaseAWrite;
    let aWriteStarted = false;
    let bWrites = 0;
    const createWritable = FileSystemFileHandle.prototype.createWritable;
    FileSystemFileHandle.prototype.createWritable = async function (...args) {
      const writer = await createWritable.apply(this, args);
      if (this.name !== "a.log" && this.name !== "b.log") return writer;
      const name = this.name;
      return {
        async write(value) {
          if (name === "a.log") {
            aWriteStarted = true;
            await new Promise((resolve) => { releaseAWrite = resolve; });
          } else bWrites += 1;
          return writer.write(value);
        },
        async close() { return writer.close(); },
        async abort() { return writer.abort(); },
      };
    };
    globalThis.__BRERA_OUTPUT_TAIL__ = {
      aWriteStarted: () => aWriteStarted,
      bWrites: () => bWrites,
      releaseA: () => releaseAWrite?.(),
    };
    window.showDirectoryPicker = async () => roots.shift() ?? null;
  });

  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => globalThis.__BRERA_OUTPUT_TAIL__.aWriteStarted());
  await page.locator("#select-folder").evaluate((element) => element.click());
  await page.waitForFunction(() => !document.querySelector("#start-project").disabled);
  await page.locator("#start-project").evaluate((element) => element.click());
  await page.waitForTimeout(100);
  assert.equal(await page.evaluate(() => globalThis.__BRERA_OUTPUT_TAIL__.bWrites()), 0);
  await page.evaluate(() => globalThis.__BRERA_OUTPUT_TAIL__.releaseA());
  await page.waitForFunction(() => globalThis.__BRERA_OUTPUT_TAIL__.bWrites() === 1);
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");

  const second = await context.newPage();
  let releaseShared;
  let firstPutStarted = false;
  let secondPutStarted = false;
  const bodies = [];
  const conditionalHeaders = [];
  let sharedBody = null;
  let sharedEtag = '"0"';
  const installSharedRoute = async (target, label) => {
    await target.route("https://output-lock.invalid/**", async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      const headers = {
        "access-control-allow-origin": "*",
        "access-control-allow-methods": "GET, PROPFIND, PUT",
        "access-control-allow-headers": "Depth, Content-Type, If-Match, If-None-Match",
        "access-control-expose-headers": "ETag",
      };
      if (request.method() === "OPTIONS") {
        await route.fulfill({ status: 204, headers });
        return;
      }
      if (request.method() === "PROPFIND") {
        if (url.pathname !== "/game/") {
          await route.fulfill({ status: 404, headers });
          return;
        }
        await route.fulfill({
          status: 207,
          headers,
          contentType: "application/xml",
          body: `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
            <d:response><d:href>/game/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            <d:response><d:href>/game/TEST.ERB</d:href><d:propstat><d:prop><d:resourcetype/></d:prop></d:propstat></d:response>
          </d:multistatus>`,
        });
        return;
      }
      if (request.method() === "PUT") {
        if (label === "A") {
          firstPutStarted = true;
          await new Promise((resolve) => { releaseShared = resolve; });
        } else {
          secondPutStarted = true;
        }
        const requestHeaders = await request.allHeaders();
        conditionalHeaders.push([
          requestHeaders["if-match"] ?? null,
          requestHeaders["if-none-match"] ?? null,
        ]);
        if (
          (requestHeaders["if-none-match"] === "*" && sharedBody !== null) ||
          (requestHeaders["if-match"] && requestHeaders["if-match"] !== sharedEtag)
        ) {
          await route.fulfill({ status: 412, headers });
          return;
        }
        sharedBody = await request.postDataBuffer();
        sharedEtag = `"${Number(sharedEtag.slice(1, -1)) + 1}"`;
        bodies.push([label, sharedBody]);
        await route.fulfill({ status: 204, headers: { ...headers, etag: sharedEtag } });
        return;
      }
      if (url.pathname === "/game/shared.log" && sharedBody !== null) {
        await route.fulfill({
          status: 200,
          headers: { ...headers, etag: sharedEtag },
          body: Buffer.from(sharedBody),
        });
        return;
      }
      const path = label === "A" ? "shared.log" : "shared.log/";
      const source = `@SYSTEM_TITLE\nPRINTL ${label}\nOUTPUTLOG "${path}"\nINPUT\nRETURN\n`;
      await route.fulfill({
        status: url.pathname === "/game/TEST.ERB" ? 200 : 404,
        headers,
        contentType: "text/plain",
        body: url.pathname === "/game/TEST.ERB" ? source : "",
      });
    });
  };
  await Promise.all([installSharedRoute(page, "A"), installSharedRoute(second, "B")]);
  const disableWebLocks = () => {
    Object.defineProperty(navigator, "locks", { configurable: true, value: undefined });
  };
  await Promise.all([page.addInitScript(disableWebLocks), second.addInitScript(disableWebLocks)]);
  await Promise.all([
    page.goto(htmlUrl),
    second.goto(htmlUrl),
  ]);
  assert.deepEqual(await Promise.all([
    page.evaluate(() => navigator.locks),
    second.evaluate(() => navigator.locks),
  ]), [undefined, undefined]);
  const launch = async (target) => {
    await target.locator("#select-mode-url").click();
    await target.locator("#source-url").fill("https://output-lock.invalid/game/");
    await target.locator("#select-url-form").evaluate((form) => form.requestSubmit());
    await target.locator("#start-project").click();
  };
  const waitForPut = async (started, label) => {
    const deadline = Date.now() + 30_000;
    while (!started()) {
      if (Date.now() >= deadline) throw new Error(`${label} log PUT did not start`);
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
  };
  await launch(page);
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Running");
  await waitForPut(() => firstPutStarted, "first");
  await launch(second);
  await new Promise((resolve) => setTimeout(resolve, 100));
  assert.equal(secondPutStarted, false);
  releaseShared();
  await waitForPut(() => secondPutStarted, "second");
  await second.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  assert.deepEqual(bodies.map(([label]) => label), ["A", "B"]);
  assert.deepEqual(conditionalHeaders, [[null, "*"], ['"1"', null]]);
  assert.match(new TextDecoder().decode(bodies[1][1]), /B/);
  await second.close();

  const denied = await context.newPage();
  await denied.goto(htmlUrl);
  await denied.evaluate(async () => {
    const text = '@SYSTEM_TITLE\nPRINTL before\nPRINTVL OUTPUTLOG("denied.log")\nPRINTL after\nINPUT\nRETURN\n';
    const storage = await navigator.storage.getDirectory();
    const directory = await storage.getDirectoryHandle(`denied-write-${crypto.randomUUID()}`, { create: true });
    const file = await directory.getFileHandle("MAIN.ERB", { create: true });
    const writer = await file.createWritable();
    await writer.write(text);
    await writer.close();
    const createWritable = FileSystemFileHandle.prototype.createWritable;
    FileSystemFileHandle.prototype.createWritable = async function (...args) {
      if (this.name === "denied.log") throw new DOMException("read-only directory", "NotAllowedError");
      return createWritable.apply(this, args);
    };
    window.showDirectoryPicker = async () => directory;
  });
  await denied.locator("#select-folder").click();
  await denied.locator("#start-project").click();
  await denied.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  const deniedOutput = await denied.locator("#console").textContent();
  assert.match(deniedOutput, /Failed to write log file denied\.log/);
  assert.match(deniedOutput, /1\s*after/);
  assert.equal(await denied.locator("#status").getAttribute("data-fault"), null);
  await denied.close();

  const pending = await context.newPage();
  await pending.goto(htmlUrl);
  await pending.evaluate(async () => {
    const storage = await navigator.storage.getDirectory();
    const directory = await storage.getDirectoryHandle(`pending-log-${crypto.randomUUID()}`, { create: true });
    const write = async (name, text) => {
      const writer = await (await directory.getFileHandle(name, { create: true })).createWritable();
      await writer.write(text);
      await writer.close();
    };
    await write("emuera.config", "Max history log lines:2\n");
    await write("MAIN.ERB", '@SYSTEM_TITLE\nFOR LOCAL, 0, 500\nPRINTFORML L{LOCAL}\nNEXT\nPRINT pending\nRESULT = OUTPUTLOG("pending.log", 1)\nINPUT\nRETURN\n');
    window.showDirectoryPicker = async () => directory;
    globalThis.pendingLogDirectory = directory;
  });
  await pending.locator("#select-folder").click();
  await pending.locator("#start-project").click();
  await pending.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer", null, { timeout: 60_000 });
  const lines = await pending.evaluate(async () => {
    const file = await (await globalThis.pendingLogDirectory.getFileHandle("pending.log")).getFile();
    return (await file.text()).trimEnd().split(/\r?\n/u);
  });
  assert.equal(lines.length, 500);
  assert.equal(lines[0], "L0");
  assert.equal(lines.at(-1), "L499");
  await pending.close();
} finally {
  try { await browser.close(); }
  finally {
    if (server?.listening) await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
  }
}

console.log("output log tail browser ok");
