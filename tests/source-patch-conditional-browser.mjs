import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";

import { launchChromium } from "./lib/browser.mjs";

const html = await readFile("brera.html");
const source = "@SYSTEM_TITLE\nPRINTL TARGET_ORIGINAL\nINPUT\nRETURN\n";
const patches = new Map([
  ["debug", '[IF_DEBUG]\nPATCH("TARGET_ORIGINAL","PATCHED")\n[ENDIF]'],
  ["release", '[IF_NDEBUG]\nPATCH("TARGET_ORIGINAL","PATCHED")\n[ENDIF]'],
  ["inactive", '[IF 0]\n@FAKE\n[ENDIF]\nPATCH("TARGET_ORIGINAL","PATCHED")'],
  ["missing", '[IF 0]\nPATCH("TARGET_ORIGINAL","PATCHED")\n[ENDIF]'],
  ["macro", '[IF FEATURE]\nPATCH("TARGET_ORIGINAL","PATCHED")\n[ENDIF]'],
  ["continued-header", '[IF FEATURE]\nPATCH("TARGET_ORIGINAL","PATCHED")\n[ENDIF]'],
  ["force", ';!;PATCH("TARGET_ORIGINAL","PATCHED")'],
  ["caret", ';^;PATCH("TARGET_ORIGINAL","PATCHED")'],
]);
const server = createServer((request, response) => {
  const [, scenario, kind, ...parts] = request.url.split("/");
  const path = parts.join("/");
  if (request.method === "PROPFIND") return response.writeHead(405, { "content-length": "1" }).end("x");
  if (request.url === "/brera.html") return response.writeHead(200, { "content-type": "text/html" }).end(html);
  if (kind === "base" && !path) return response.end('<a href="MAIN.ERB">MAIN.ERB</a><a href="HEADER.ERH">HEADER.ERH</a>');
  if (kind === "base" && path === "MAIN.ERB") return response.end(source);
  if (kind === "base" && path === "HEADER.ERH") {
    return response.end(scenario === "continued-header"
      ? "{\n#DEFINE FIRST\n[IF NEVER]\n}\n#DEFINE FEATURE 1\n"
      : "#DEFINE FEATURE 1\n");
  }
  if (kind === "ext" && !path) return response.end('<a href="extension.json">extension.json</a><a href="MOD.ERB">MOD.ERB</a>');
  if (kind === "ext" && path === "extension.json") return response.end(JSON.stringify({ apiVersion: 1, id: "test", priority: 100, targets: ["*"] }));
  if (kind === "ext" && path === "MOD.ERB") return response.end(`${patches.get(scenario)}\n@EXT\nRETURN\n`);
  return response.writeHead(404).end();
});
await new Promise(resolve => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;
const browser = await launchChromium();
try {
  for (const [scenario, debugMode, applied] of [
    ["debug", false, false],
    ["debug", true, true],
    ["release", false, true],
    ["release", true, false],
    ["inactive", false, true],
    ["missing", false, false],
    ["macro", false, true],
    ["continued-header", false, true],
    ["force", false, true],
    ["caret", false, true],
  ]) {
    const page = await browser.newPage();
    try {
      await page.goto(origin + "/brera.html");
      if (debugMode) {
        await page.locator("#open-settings").click();
        await page.locator("#setting-debug-mode").check();
        await page.locator("#open-settings").click();
      }
      await page.locator("#select-extension-mode-url").click();
      await page.locator("#extension-url").fill(`${origin}/${scenario}/ext/`);
      await page.locator("#apply-extension-url").click();
      await page.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent !== "None");
      await page.locator("#select-mode-url").click();
      await page.locator("#source-url").fill(`${origin}/${scenario}/base/`);
      await page.locator("#select-url-form").evaluate(form => form.requestSubmit());
      await page.locator("#start-project").click();
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer", null, { timeout: 60_000 });
      const output = await page.locator("#console").innerText();
      assert.match(output, applied ? /PATCHED/ : /TARGET_ORIGINAL/, `${scenario}, debug=${debugMode}`);
      assert.doesNotMatch(output, applied ? /TARGET_ORIGINAL/ : /PATCHED/, `${scenario}, debug=${debugMode}`);
    } finally {
      await page.close();
    }
  }
} finally {
  await browser.close();
  await new Promise(resolve => server.close(resolve));
}
console.log("conditional source patch browser ok");
