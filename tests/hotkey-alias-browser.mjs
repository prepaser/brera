import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";

import { encode } from "@msgpack/msgpack";

import { launchChromium } from "./lib/browser.mjs";

const html = await readFile("brera.html");
const encoder = new TextEncoder();
const modes = ["local", "loose", "index", "pack"];
const projects = new Map(modes.map((mode) => [mode, new Map([
  ["MAIN.ERB", "@SYSTEM_TITLE\nPRINTL READY\nINPUT\nRETURN\n"],
  ["emuera.config", "SortWithFilename:YES\nUseKeyMacro:YES\n"],
  ["HOTKEY.ERB", "@HOTKEY(KEY)\nRETURN -1\n"],
  ["hotkey.erb", "@HOTKEY(KEY)\nRETURN -1\n"],
])]));
const reads = new Map();
const server = createServer((request, response) => {
  const url = new URL(request.url, "http://localhost");
  if (url.pathname === "/brera.html") {
    response.writeHead(200, { "content-type": "text/html; charset=utf-8" }).end(html);
    return;
  }
  if (request.method === "PROPFIND") {
    response.writeHead(405, { "content-length": "1" }).end("x");
    return;
  }
  const [mode, ...components] = url.pathname.slice(1).split("/");
  const path = decodeURIComponent(components.join("/"));
  const files = projects.get(mode);
  if (!files) {
    response.writeHead(404).end();
    return;
  }
  reads.set(`${mode}/${path}`, (reads.get(`${mode}/${path}`) ?? 0) + 1);
  if (!path) {
    response.writeHead(200, { "content-type": "text/html" })
      .end([...files.keys()].map((file) => `<a href="${file}">${file}</a>`).join("\n"));
    return;
  }
  if (path === ".brera-project.json" && mode === "index") {
    response.writeHead(200, { "content-type": "application/json" })
      .end(JSON.stringify({ version: 1, files: [...files.keys()] }));
    return;
  }
  if (path === ".brera-project.msgpack" && mode === "pack") {
    response.writeHead(200, { "content-type": "application/octet-stream" }).end(encode({
      version: 1,
      files: [...files].map(([path, value]) => ({ path, data: encoder.encode(value) })),
    }));
    return;
  }
  const value = files.get(path);
  if (value === undefined) response.writeHead(404).end();
  else response.writeHead(200, { "content-type": "text/plain; charset=utf-8" }).end(value);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await launchChromium();
try {
  for (const mode of modes) {
    const page = await browser.newPage();
    try {
      await page.goto(`${origin}/brera.html`);
      if (mode === "local") {
        await page.evaluate((entries) => {
          const files = new Map(entries);
          globalThis.hotkeyAliasFiles = files;
          globalThis.hotkeyAliasReads = 0;
          const file = (name) => ({
            kind: "file",
            name,
            async getFile() {
              if (name === "hotkey.erb") globalThis.hotkeyAliasReads += 1;
              return new File([files.get(name)], name, { lastModified: 1 });
            },
          });
          globalThis.showDirectoryPicker = async () => ({
            kind: "directory",
            name: "hotkey-alias-test",
            async *entries() {
              for (const name of files.keys()) yield [name, file(name)];
            },
            async getFileHandle(name) {
              if (files.has(name)) return file(name);
              throw new DOMException("missing", "NotFoundError");
            },
            async getDirectoryHandle() {
              throw new DOMException("missing", "NotFoundError");
            },
          });
        }, [...projects.get(mode)]);
        await page.locator("#select-folder").click();
        await page.locator("#start-project").click();
      } else {
        await page.locator("#select-mode-url").click();
        await page.locator("#source-url").fill(`${origin}/${mode}/`);
        await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
        await page.locator("#start-project").click();
      }
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer", null, { timeout: 60_000 });
      assert.match(await page.locator("#console").textContent(), /READY/);
      await page.locator("#open-settings").click();
      await page.locator("#setting-hot-reload-poll").fill("1");
      await page.locator("#setting-hot-reload").check();
      await page.locator("#open-settings").click();
      if (mode === "local") {
        await page.evaluate(() => globalThis.hotkeyAliasFiles.set("hotkey.erb", "@HOTKEY(KEY)\nRETURN 42\n"));
      } else {
        projects.get(mode).set("hotkey.erb", "@HOTKEY(KEY)\nRETURN 42\n");
      }
      await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Hot reload applied", null, { timeout: 45_000 });
      assert.match(await page.locator("#console").textContent(), /READY/);
      const aliasReads = mode === "local"
        ? await page.evaluate(() => globalThis.hotkeyAliasReads)
        : reads.get(`${mode}/hotkey.erb`) ?? 0;
      assert.ok(aliasReads > 0 || mode === "pack");
      console.log(JSON.stringify({ mode, input: true, aliasChange: "Hot reload applied", aliasReads }));
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
  await new Promise((resolve) => server.close(resolve));
}
console.log("hotkey alias browser ok");
