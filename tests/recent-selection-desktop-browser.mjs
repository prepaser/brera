import assert from "node:assert/strict";

import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.addInitScript(() => {
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "native-recent-nonce";
    globalThis.__BRERA_DESKTOP_CALLS__ = [];
    globalThis.__BRERA_NATIVE_REOPEN_FAIL_KIND__ = "";
    globalThis.__BRERA_REOPEN_URLS__ = [];
    globalThis.breraDesktopBeginSettingsWriter = async () => 1;
    globalThis.breraDesktopReadSettings = async (key) =>
      localStorage.getItem(`brera-native-setting:${key}`) ?? "";
    globalThis.breraDesktopWriteSettings = async (key, value) => {
      localStorage.setItem(`brera-native-setting:${key}`, value);
    };
    globalThis.breraDesktopCompareSettings = async (key, expected, value) => {
      if ((localStorage.getItem(`brera-native-setting:${key}`) ?? "") !== expected) return false;
      localStorage.setItem(`brera-native-setting:${key}`, value);
      return true;
    };
    globalThis.breraDesktopBeginPage = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["begin", pageId, nonce]);
    };
    globalThis.breraDesktopHeartbeat = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["heartbeat", pageId, nonce]);
    };
    globalThis.breraDesktopEndPage = async (pageId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["end", pageId, nonce]);
    };
    globalThis.breraDesktopPickDirectory = async (kind, nonce, pageId) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["pick", kind, nonce, pageId]);
      const mount = kind === "project"
        ? { mountId: `picked-project-${Date.now()}`, url: "https://native-recent.test/project/", name: "Native project", identity: "native-path:project", warning: "Folder history could not be saved." }
        : { mountId: `picked-extension-${Date.now()}`, url: "https://native-recent.test/extension/", name: "Native extension", identity: "native-path:extension" };
      return mount;
    };
    globalThis.breraDesktopReopenDirectory = async (kind, nonce, pageId, identity) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["reopen", kind, nonce, pageId, identity]);
      if (globalThis.__BRERA_NATIVE_REOPEN_FAIL_KIND__ === kind) throw new Error("remembered directory is unavailable");
      const expected = kind === "project" ? "native-path:project" : "native-path:extension";
      if (identity !== expected) throw new Error("unexpected directory identity");
      const url = `https://native-recent.test/${kind}/?mount=reopened-${Date.now()}`;
      globalThis.__BRERA_REOPEN_URLS__.push(url);
      return {
        mountId: `reopened-${kind}-${Date.now()}`,
        url,
        name: kind === "project" ? "Native project" : "Native extension",
        identity,
        ...(kind === "project" ? { warning: "Folder history could not be saved." } : {}),
      };
    };
    globalThis.breraDesktopReleaseMount = async (mountId, nonce) => {
      globalThis.__BRERA_DESKTOP_CALLS__.push(["release", mountId, nonce]);
    };
  });
  await page.route("https://native-recent.test/**", async (route) => {
    if (route.request().method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers: { "access-control-allow-origin": "*", "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND", "access-control-allow-headers": "*" } });
      return;
    }
    if (route.request().method() === "PROPFIND") {
      await route.fulfill({ status: 405, headers: { "access-control-allow-origin": "*", "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND", "access-control-allow-headers": "*" } });
      return;
    }
    const path = new URL(route.request().url()).pathname;
    const bodies = {
      "/project/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/project/TEST.ERB": '@SYSTEM_TITLE\nPRINTL "Native recent project"\nINPUT\nRETURN\n',
      "/extension/": '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension/extension.json": JSON.stringify({ apiVersion: 1, id: "native-recent-extension", name: "Native recent extension", targets: ["*"] }),
      "/extension/PATCH.ERB": 'PATCH("Native recent project", "Native recent patched")\n@NATIVE_RECENT\nRETURN\n',
    };
    const body = bodies[path];
    await route.fulfill({
      status: body === undefined ? 404 : 200,
      headers: {
        "access-control-allow-origin": "*",
        "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND",
        "access-control-allow-headers": "*",
      },
      contentType: path.endsWith("/") ? "text/html" : "text/plain",
      body: body ?? "",
    });
  });

  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.locator("#select-extension").click();
  await waitForStatus(page, "Extension ready: Native recent extension");
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Folder history could not be saved.");
  assert.match(await page.locator("#console").textContent(), /Native recent patched/);

  await page.locator("#toolbar-select").click();
  await page.waitForFunction(() => document.querySelector("#select-recent-projects .select-history-open") !== null);
  await page.waitForFunction(() => localStorage.getItem("brera-native-setting:recent-selections") !== null);
  await page.reload();
  await page.waitForFunction(() => document.querySelector("#select-recent-projects .select-history-open") !== null);

  await page.locator("#select-recent-projects .select-history-open").first().click();
  await page.waitForFunction(() => globalThis.__BRERA_DESKTOP_CALLS__.some((call) => call[0] === "reopen" && call[1] === "project"));
  assert.equal((await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__)).filter((call) => call[0] === "reopen").length, 1);
  assert.equal(await page.locator("#project-select").isVisible(), true);
  await page.locator("#select-recent-extensions .select-history-open").first().click();
  await page.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent === "Native recent extension");
  await page.locator("#start-project").click();
  await waitForStatus(page, "Waiting input");
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice === "Folder history could not be saved.");
  const calls = await page.evaluate(() => globalThis.__BRERA_DESKTOP_CALLS__);
  const reopenCalls = calls.filter((call) => call[0] === "reopen");
  assert.equal(calls.filter((call) => call[0] === "pick").length, 0, "reload restore must not open a picker");
  assert.equal(reopenCalls.length, 2);
  assert.ok(reopenCalls.every((call) => call[2] === "native-recent-nonce"));
  assert.deepEqual(reopenCalls.map((call) => call[1]), ["project", "extension"]);
  assert.deepEqual(reopenCalls.map((call) => call[4]), ["native-path:project", "native-path:extension"]);
  assert.ok(reopenCalls.every((call) => typeof call[3] === "string" && call[3].length > 0));
  const reopenedUrls = await page.evaluate(() => globalThis.__BRERA_REOPEN_URLS__);
  assert.equal(reopenedUrls.length, 2);
  assert.ok(reopenedUrls.every((url) => url.includes("mount=reopened-")));
  const nativeSettings = await page.evaluate(() => JSON.parse(localStorage.getItem("brera-native-setting:recent-selections") ?? "null"));
  assert.ok(nativeSettings?.projects?.[0]?.source?.kind === "desktop");
  assert.equal(JSON.stringify(nativeSettings).includes('"url"'), false, "native recent history must not persist desktop URLs");
  assert.match(await page.locator("#console").textContent(), /Native recent patched/);

  await page.locator("#toolbar-select").click();
  await page.evaluate(() => { globalThis.__BRERA_NATIVE_REOPEN_FAIL_KIND__ = "extension"; });
  await page.locator("#select-recent-extensions .select-history-open").first().click();
  await waitForSelectionFailure(page);
  assert.match(await page.locator("#console").textContent(), /Native recent patched/);
  assert.equal(await page.locator("#select-recent-projects .select-history-open").count(), 1);
  assert.equal(await page.locator("#select-recent-extensions .select-history-open").count(), 1);

  await page.evaluate(() => { globalThis.__BRERA_NATIVE_REOPEN_FAIL_KIND__ = "project"; });
  if (await page.locator("#project-select").isHidden()) await page.locator("#toolbar-select").click();
  await page.locator("#select-recent-projects .select-history-open").first().click();
  await waitForSelectionFailure(page);
  assert.match(await page.locator("#console").textContent(), /Native recent patched/);
} finally {
  await browser.close();
}

console.log("desktop recent selection browser ok");

async function waitForSelectionFailure(page) {
  await page.waitForFunction(() => {
    const status = document.querySelector("#status");
    const message = document.querySelector("#home-status")?.innerText || status?.dataset.notice || "";
    return /unavailable|failed|remembered/i.test(message);
  }, undefined, { timeout: 30_000 });
}

async function waitForStatus(page, expected) {
  try {
    await page.waitForFunction(
      (value) => document.querySelector("#status")?.textContent === value,
      expected,
      { timeout: 60_000 },
    );
  } catch (error) {
    const actual = await page.evaluate(() => ({
      status: document.querySelector("#status")?.textContent,
      calls: globalThis.__BRERA_DESKTOP_CALLS__,
      label: document.querySelector("#select-extension-label")?.textContent,
    }));
    throw new Error(`expected status ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`, { cause: error });
  }
}
