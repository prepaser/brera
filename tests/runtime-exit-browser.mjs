import assert from "node:assert/strict";
import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { launchChromium } from "./lib/browser.mjs";
import { installLocalPicker } from "./lib/era-provider-harness.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const browser = await launchChromium();
const fixtureRoot = await makeWorkspaceTemp("brera-runtime-exit-");
const htmlPath = new URL("../brera.html", import.meta.url);
const html = htmlPath.href;
const htmlSource = await readFile(htmlPath, "utf8");
let fixtureId = 0;

async function localFixture(name, source, extensionSource = null) {
  const fixture = join(fixtureRoot, `${name}-${fixtureId++}`);
  const projectPath = join(fixture, "project");
  await mkdir(join(projectPath, "ERB"), { recursive: true });
  await writeFile(join(projectPath, "ERB", "MAIN.ERB"), source);
  let extensionPath = null;
  if (extensionSource) {
    extensionPath = join(fixture, "extension");
    await mkdir(extensionPath, { recursive: true });
    await writeFile(join(extensionPath, "extension.json"), JSON.stringify({
      apiVersion: 1,
      id: "runtime-exit-extension",
      name: "Runtime exit extension",
      targets: ["*"],
    }));
    await writeFile(join(extensionPath, "PATCH.ERB"), extensionSource);
  }
  return { name, projectPath, extensionPath };
}

async function localPage(fixtures, extensionFixture) {
  const page = await browser.newPage({ viewport: { width: 1100, height: 740 } });
  const pageErrors = [];
  const consoleErrors = [];
  page.__runtimeExitPageErrors = pageErrors;
  page.__runtimeExitConsoleErrors = consoleErrors;
  page.on("pageerror", (error) => pageErrors.push(error.message));
  page.on("console", (message) => {
    if (message.type() === "error") consoleErrors.push(message.text().slice(0, 500));
  });
  const urlRequests = [];
  await installUrlProvider(page, urlRequests);
  try {
    await page.goto(html, { timeout: 60_000 });
  } catch (error) {
    console.error("runtime-exit HTML navigation diagnostic", await page.evaluate(() => ({
      readyState: document.readyState,
      status: document.querySelector("#status")?.textContent,
      appState: document.querySelector(".app")?.dataset.state,
      console: document.querySelector("#console")?.textContent?.slice(-1000),
    })).catch(() => null), { pageErrors, consoleErrors });
    throw error;
  }
  const harnesses = [];
  await page.evaluate(() => { globalThis.__BRERA_EXIT_PROJECT_ROOTS__ = {}; });
  for (const fixture of fixtures) {
    const harness = await installLocalPicker(page, { projectPath: fixture.projectPath });
    harnesses.push(harness);
    await page.evaluate((name) => {
      globalThis.__BRERA_EXIT_PROJECT_ROOTS__[name] = globalThis.__BRERA_TEST_DIRECTORY__;
    }, fixture.name);
  }
  let extensionHarness = null;
  if (extensionFixture?.extensionPath) {
    extensionHarness = await installLocalPicker(page, { projectPath: extensionFixture.extensionPath });
    harnesses.push(extensionHarness);
    await page.evaluate(() => {
      globalThis.__BRERA_EXIT_EXTENSION_ROOT__ = globalThis.__BRERA_TEST_DIRECTORY__;
    });
  }
  await page.evaluate((extensionName) => {
    globalThis.__BRERA_EXIT_PROJECT_NAME__ = "";
    globalThis.showDirectoryPicker = async ({ id }) => id === "brera-extension"
      ? globalThis.__BRERA_EXIT_EXTENSION_ROOT__
      : globalThis.__BRERA_EXIT_PROJECT_ROOTS__[globalThis.__BRERA_EXIT_PROJECT_NAME__];
  }, extensionFixture?.name ?? "");
  return {
    page,
    pageErrors,
    consoleErrors,
    urlRequests,
    async close() {
      await page.close();
      await Promise.all(harnesses.map((harness) => harness.dispose()));
    },
  };
}

async function diagnostic(page) {
  return {
    ...(await page.evaluate(() => ({
      status: document.querySelector("#status")?.textContent,
      inputAccepted: document.querySelector("#status")?.dataset.inputAccepted,
      appState: document.querySelector(".app")?.dataset.state,
      projectHidden: document.querySelector("#project-select")?.hidden,
      exit: {
        hidden: document.querySelector("#confirm-runtime-exit")?.hidden,
        text: document.querySelector("#confirm-runtime-exit")?.textContent,
      },
      console: document.querySelector("#console")?.textContent?.slice(-1500),
    }))),
    pageErrors: page.__runtimeExitPageErrors ?? [],
    consoleErrors: page.__runtimeExitConsoleErrors ?? [],
  };
}

async function gotoWithDiagnostic(page, url) {
  try {
    await page.goto(url, { timeout: 60_000 });
  } catch (error) {
    console.error("runtime-exit navigation diagnostic", await diagnostic(page));
    throw error;
  }
}

async function reloadWithDiagnostic(page) {
  try {
    await page.reload({ timeout: 60_000 });
  } catch (error) {
    console.error("runtime-exit reload diagnostic", await diagnostic(page));
    throw error;
  }
}

async function waitForPage(page, label, predicate, arg) {
  try {
    await page.waitForFunction(predicate, arg);
  } catch (error) {
    console.error(`runtime-exit ${label} diagnostic`, await diagnostic(page));
    throw error;
  }
}

async function waitForPrompt(page, label) {
  await waitForPage(page, `${label} prompt`, (expected) => {
      const button = document.querySelector("#confirm-runtime-exit");
      return button && !button.hidden && button.textContent === expected;
    }, label);
}

async function waitForClosed(page) {
  await waitForPage(page, "closed state", () =>
      document.querySelector("#project-select")?.hidden === false &&
      document.querySelector("#confirm-runtime-exit")?.hidden !== false &&
      document.querySelector("#status")?.textContent === "Game closed. Browser tabs must be closed manually.");
  assert.equal(await page.locator(".app").getAttribute("data-state"), "idle");
  assert.equal(await page.locator("#command-input").isEnabled(), false);
}

async function waitForStatus(page, expected) {
  await waitForPage(page, `${expected} status`, (text) => document.querySelector("#status")?.textContent === text, expected);
}

async function startLocal(page, projectName, extension = false) {
  await page.evaluate((name) => { globalThis.__BRERA_EXIT_PROJECT_NAME__ = name; }, projectName);
  if (extension) {
    await page.locator("#select-extension").click();
    await waitForPage(page, "local extension selection", () =>
      document.querySelector("#select-extension-label")?.textContent === "Runtime exit extension");
  }
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
}

function installNativeBridge(page) {
  return page.evaluate(() => {
    globalThis.__BRERA_DESKTOP__ = true;
    globalThis.__BRERA_DESKTOP_NONCE__ = "runtime-exit-native-test";
    globalThis.__runtimeExitNativeCalls = { begin: [], restart: [], quit: [] };
    globalThis.breraDesktopBeginPage = async (...args) => globalThis.__runtimeExitNativeCalls.begin.push(args);
    globalThis.breraDesktopHeartbeat = async () => {};
    globalThis.breraDesktopEndPage = async () => {};
    globalThis.breraDesktopRestart = async (...args) => globalThis.__runtimeExitNativeCalls.restart.push(args);
    globalThis.breraDesktopQuit = async (...args) => globalThis.__runtimeExitNativeCalls.quit.push(args);
  });
}

async function installUrlProvider(page, requests) {
  const headers = {
    "access-control-allow-origin": "*",
    "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND",
    "access-control-allow-headers": "*",
    "access-control-expose-headers": "DAV, Allow, ETag",
    dav: "1",
  };
  await page.route("https://runtime-exit.test/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    requests.push({ method: request.method(), path: url.pathname });
    if (request.method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers });
      return;
    }
    if (request.method() === "PROPFIND") {
      await route.fulfill({ status: 405, headers });
      return;
    }
    const bodies = {
      "/project/": '<a href=".brera-project.json">project</a><a href="ERB/">ERB/</a>',
      "/project/.brera-project.json": JSON.stringify({ version: 1, files: ["ERB/MAIN.ERB"] }),
      "/project/ERB/": '<a href="MAIN.ERB">MAIN.ERB</a>',
      "/project/ERB/MAIN.ERB": '@SYSTEM_TITLE\nPRINTL "native base marker"\nQUIT_AND_RESTART\nPRINTL "AFTER_NATIVE_QUIT"\nRETURN\n',
      "/extension/": '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension/extension.json": JSON.stringify({
        apiVersion: 1,
        id: "runtime-exit-native-extension",
        name: "Native exit extension",
        targets: ["*"],
      }),
      "/extension/PATCH.ERB": 'PATCH("native base marker", "native extension marker")\n@NATIVE_EXIT_EXTENSION\nRETURN\n',
      "/collection-project/": '<a href=".brera-project.json">project</a><a href="ERB/">ERB/</a>',
      "/collection-project/.brera-project.json": JSON.stringify({ version: 1, files: ["ERB/MAIN.ERB"] }),
      "/collection-project/ERB/": '<a href="MAIN.ERB">MAIN.ERB</a>',
      "/collection-project/ERB/MAIN.ERB": '@SYSTEM_TITLE\nPRINTL "collection base"\nINPUT\nQUIT_AND_RESTART\nRETURN\n',
      "/collection/": '<a href="a/">a/</a><a href="b/">b/</a>',
      "/collection/a/": '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/collection/b/": '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/collection/a/extension.json": JSON.stringify({ apiVersion: 1, id: "collection-a", name: "Collection A", targets: ["*"], priority: 10 }),
      "/collection/b/extension.json": JSON.stringify({ apiVersion: 1, id: "collection-b", name: "Collection B", targets: ["*"], priority: 20 }),
      "/collection/a/PATCH.ERB": 'PATCH("collection base", "selected a")\n@COLLECTION_A\nRETURN\n',
      "/collection/b/PATCH.ERB": 'PATCH("collection base", "selected b")\n@COLLECTION_B\nRETURN\n',
    };
    const body = bodies[url.pathname];
    await route.fulfill({
      status: body === undefined ? 404 : 200,
      headers,
      contentType: url.pathname.endsWith("/") ? "text/html; charset=utf-8" : "application/octet-stream",
      body: body ?? "",
    });
  });
}

async function installPlayerProvider(page) {
  const requests = [];
  const headers = {
    "access-control-allow-origin": "*",
    "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND",
    "access-control-allow-headers": "*",
    dav: "1",
  };
  await page.route("https://runtime-exit-player.test/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    requests.push({ method: request.method(), path: url.pathname });
    if (url.pathname === "/player.html") {
      await route.fulfill({ status: 200, headers, contentType: "text/html", body: htmlSource });
      return;
    }
    if (request.method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers });
      return;
    }
    if (request.method() === "PROPFIND") {
      await route.fulfill({ status: 405, headers });
      return;
    }
    if (url.pathname === "/_session") {
      await route.fulfill({ status: 204, headers });
      return;
    }
    const bodies = {
      "/": '<a href="ERB/">ERB/</a>',
      "/ERB/": '<a href="MAIN.ERB">MAIN.ERB</a>',
      "/ERB/MAIN.ERB": '@SYSTEM_TITLE\nPRINTL "player restart marker"\nFORCE_QUIT_AND_RESTART\nPRINTL "AFTER_PLAYER_RESTART"\nRETURN\n',
    };
    const body = bodies[url.pathname];
    await route.fulfill({
      status: body === undefined ? 404 : 200,
      headers,
      contentType: url.pathname.endsWith("/") ? "text/html; charset=utf-8" : "application/octet-stream",
      body: body ?? "",
    });
  });
  return requests;
}

try {
  const clickExit = await localFixture(
    "quit-click",
    '@SYSTEM_TITLE\nPRINTBUTTON "First", 1\nINPUT\nPRINTBUTTON "Stale after quit", 2\nQUIT\nPRINTL "AFTER_QUIT"\nRETURN\n',
  );
  const enterExit = await localFixture(
    "quit-enter",
    '@SYSTEM_TITLE\nQUIT\nPRINTL "AFTER_ENTER_QUIT"\nRETURN\n',
  );
  const startupExit = await localFixture(
    "force-quit-startup",
    '@SYSTEM_TITLE\nPRINTL "startup exit"\nFORCE_QUIT\nPRINTL "AFTER_FORCE_QUIT"\nRETURN\n',
  );
  const restart = await localFixture(
    "restart-extension",
    '#DIM GLOBAL VM_RUN\n#DIM SAVEDATA EPHEMERAL_VALUE\n@SYSTEM_TITLE\nVM_RUN = VM_RUN + 1\nPRINTFORML RUN={VM_RUN}\nPRINTL "base restart marker"\nIF EXISTFILE("restart.marker")\nPRINTFORML POST={VM_RUN}:{EXISTFILE("save01.sav") + EXISTFILE("sav/save01.sav")}\nRETURN\nENDIF\nEPHEMERAL_VALUE = 42\nSAVEDATA 1, "memory-only value"\nPRINTFORML PRE={VM_RUN}:{EXISTFILE("save01.sav") + EXISTFILE("sav/save01.sav")}\nQUIT_AND_RESTART\nPRINTL "AFTER_RESTART_COMMAND"\nRETURN\n',
    'PATCH("base restart marker", "extension restart marker")\n@EXIT_EXTENSION\nRETURN\n',
  );
  const local = await localPage([clickExit, enterExit, startupExit, restart], restart);
  try {
    const page = local.page;
    await startLocal(page, clickExit.name);
    await waitForPage(page, "first input", () => document.querySelector("#status")?.dataset.inputAccepted === "true");
    await page.locator("button.console-choice:enabled").click();
    await waitForPrompt(page, "Exit");
    const stale = page.locator('#console button.console-choice').filter({ hasText: "Stale after quit" });
    assert.equal(await stale.count(), 1);
    assert.equal(await stale.isDisabled(), true);
    assert.equal(await page.locator("#console button.console-choice:enabled").count(), 0);
    assert.equal(await page.locator("#command-input").isDisabled(), true);
    assert.doesNotMatch(await page.locator("#console").textContent(), /AFTER_QUIT/);
    assert.equal(await page.locator("#confirm-runtime-exit").textContent(), "Exit");
    await page.locator("#confirm-runtime-exit").click();
    await waitForClosed(page);
    assert.doesNotMatch(await page.locator("#console").textContent(), /AFTER_QUIT/);

    await startLocal(page, enterExit.name);
    await waitForPrompt(page, "Exit");
    assert.doesNotMatch(await page.locator("#console").textContent(), /AFTER_ENTER_QUIT/);
    await page.keyboard.press("Enter");
    await waitForClosed(page);

    await startLocal(page, startupExit.name);
    await waitForStatus(page, "Game closed. Browser tabs must be closed manually.");
    assert.equal(await page.locator("#project-select").isVisible(), true);
    assert.equal(await page.locator("#confirm-runtime-exit").isHidden(), true);
    assert.equal(await page.locator(".app").getAttribute("data-state"), "idle");
    assert.doesNotMatch(await page.locator("#console").textContent(), /AFTER_FORCE_QUIT/);

    await page.locator("#open-settings").click();
    await page.locator("#setting-memory-only-writes").check();
    await page.locator("#open-settings").click();
    await startLocal(page, restart.name, true);
    await waitForPrompt(page, "Restart");
    const firstConsole = await page.locator("#console").textContent();
    assert.match(firstConsole, /extension restart marker/);
    assert.match(firstConsole, /RUN=1/);
    assert.match(firstConsole, /PRE=1:1/);
    assert.doesNotMatch(firstConsole, /base restart marker|AFTER_RESTART_COMMAND/);
    await writeFile(join(restart.projectPath, "restart.marker"), "restart");
    await page.locator("#confirm-runtime-exit").click();
    await waitForStatus(page, "Stopped");
    const restartedConsole = await page.locator("#console").textContent();
    assert.match(restartedConsole, /extension restart marker/);
    assert.match(restartedConsole, /RUN=1/);
    assert.match(restartedConsole, /POST=1:0/);
    assert.doesNotMatch(restartedConsole, /base restart marker|AFTER_RESTART_COMMAND/);
    assert.equal((restartedConsole.match(/extension restart marker/g) ?? []).length, 1);
    assert.equal(await page.locator("#select-extension-label").textContent(), "Runtime exit extension");

    await page.locator("#toolbar-select").click();
    if (await page.locator("#clear-extension").isVisible()) await page.locator("#clear-extension").click();
    await waitForPage(page, "extension clear", () => document.querySelector("#select-extension-label")?.textContent?.startsWith("None"));
    await installNativeBridge(page);
    await page.locator("#select-extension-mode-url").click();
    await page.locator("#extension-url").fill("https://runtime-exit.test/extension/");
    await page.locator("#apply-extension-url").click();
    await waitForPage(page, "native extension selection", () =>
      document.querySelector("#select-extension-label")?.textContent?.startsWith("Native exit extension"));
    await page.locator("#select-mode-url").click();
    await page.locator("#source-url").fill("https://runtime-exit.test/project/");
    await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
    await page.locator("#start-project").click();
    await waitForPrompt(page, "Restart");
    assert.match(await page.locator("#console").textContent(), /native extension marker/);
    assert.deepEqual(await page.evaluate(() => globalThis.__runtimeExitNativeCalls.restart), []);
    const settingsWriteSequence = await page.evaluate(async () => {
      globalThis.breraDesktopRestart = async (...args) => {
        if (globalThis.__runtimeExitNativeCalls.restart.push(args) === 1) throw new Error("injected process start failure");
      };
      globalThis.__runtimeExitSettingsWrites = [];
      const settings = new Map();
      globalThis.breraDesktopBeginSettingsWriter = async () => 1;
      globalThis.breraDesktopReadSettings = async key => settings.get(key) ?? "";
      globalThis.breraDesktopWriteSettings = async (key, encoded) => { settings.set(key, encoded); };
      globalThis.breraDesktopCompareSettings = async (key, expected, encoded) => {
        globalThis.__runtimeExitSettingsWrites.push(JSON.parse(encoded).showConsoleSize);
        if (globalThis.__runtimeExitSettingsWrites.length === 1) {
          await new Promise(resolve => { globalThis.releaseExitSettingsWrite = resolve; });
        }
        if (globalThis.failNextExitSettingsWrite) {
          globalThis.failNextExitSettingsWrite = false;
          await new Promise(resolve => { globalThis.releaseExitSettingsFailure = resolve; });
          throw new Error("injected settings write failure");
        }
        if ((settings.get(key) ?? "") !== expected) return false;
        settings.set(key, encoded);
        return true;
      };
      const control = document.querySelector("#setting-show-console-size");
      const initial = control.checked;
      control.checked = !initial;
      control.dispatchEvent(new Event("change", { bubbles: true }));
      while (!globalThis.releaseExitSettingsWrite) await new Promise(resolve => setTimeout(resolve, 0));
      control.checked = initial;
      control.dispatchEvent(new Event("change", { bubbles: true }));
      return [!initial, initial];
    });
    await page.waitForFunction(() => typeof globalThis.releaseExitSettingsWrite === "function");
    await page.locator("#confirm-runtime-exit").click();
    await page.waitForTimeout(100);
    assert.deepEqual(await page.evaluate(() => globalThis.__runtimeExitNativeCalls.restart), []);
    assert.deepEqual(await page.evaluate(() => globalThis.__runtimeExitSettingsWrites), settingsWriteSequence);
    await page.evaluate(() => globalThis.releaseExitSettingsWrite());
    await waitForStatus(page, "injected process start failure");
    await waitForPrompt(page, "Restart");
    assert.equal(await page.locator("#project-select").isHidden(), true);
    assert.match(await page.locator("#console").textContent(), /native extension marker/);
    assert.deepEqual(await page.evaluate(() => globalThis.__runtimeExitSettingsWrites), settingsWriteSequence);
    const retriedSetting = await page.evaluate(() => {
      globalThis.failNextExitSettingsWrite = true;
      const control = document.querySelector("#setting-show-console-size");
      control.checked = !control.checked;
      control.dispatchEvent(new Event("change", { bubbles: true }));
      return control.checked;
    });
    await page.waitForFunction(() => typeof globalThis.releaseExitSettingsFailure === "function");
    await page.locator("#confirm-runtime-exit").click();
    await page.locator("#confirm-runtime-exit").waitFor({ state: "hidden" });
    await page.evaluate(() => globalThis.releaseExitSettingsFailure());
    await waitForStatus(page, "injected settings write failure");
    await waitForPrompt(page, "Restart");
    assert.equal(await page.locator("#project-select").isHidden(), true);
    assert.equal(await page.evaluate(() => globalThis.__runtimeExitNativeCalls.restart.length), 1);
    await page.locator("#confirm-runtime-exit").click();
    await waitForPage(page, "native restart retry", () => globalThis.__runtimeExitNativeCalls.restart.length === 2);
    assert.deepEqual(await page.evaluate(() => globalThis.__runtimeExitSettingsWrites), [...settingsWriteSequence, retriedSetting, retriedSetting]);
    const [serialized, nonce, pageId] = await page.evaluate(() => globalThis.__runtimeExitNativeCalls.restart.at(-1));
    const context = JSON.parse(serialized);
    assert.equal(nonce, "runtime-exit-native-test");
    assert.equal(typeof pageId, "string");
    assert.equal(context.project.kind, "url");
    assert.equal(context.project.url, "https://runtime-exit.test/project/");
    assert.equal(context.extension.kind, "url");
    assert.equal(context.extension.url, "https://runtime-exit.test/extension/");
    assert.deepEqual(context.extension.packages, [{ path: "", id: "runtime-exit-native-extension", name: "Native exit extension", priority: 100 }]);
    assert.equal(context.restarted, true);
    await page.waitForTimeout(100);
    assert.equal(await page.evaluate(() => globalThis.__runtimeExitNativeCalls.restart.length), 2);

    await page.addInitScript(({ serialized: restartContext, restartNonce }) => {
      globalThis.__BRERA_DESKTOP__ = true;
      globalThis.__BRERA_DESKTOP_NONCE__ = restartNonce;
      globalThis.__BRERA_RESTART_CONTEXT__ = JSON.parse(restartContext);
      globalThis.__runtimeExitBootContextProvided__ = true;
      globalThis.__runtimeExitNativeCalls = { begin: [], restart: [], quit: [] };
      globalThis.breraDesktopBeginPage = async (...args) => globalThis.__runtimeExitNativeCalls.begin.push(args);
      globalThis.breraDesktopHeartbeat = async () => {};
      globalThis.breraDesktopEndPage = async () => {};
      globalThis.breraDesktopRestart = async (...args) => globalThis.__runtimeExitNativeCalls.restart.push(args);
      globalThis.breraDesktopQuit = async (...args) => globalThis.__runtimeExitNativeCalls.quit.push(args);
    }, { serialized, restartNonce: nonce });
    await reloadWithDiagnostic(page);
    await waitForPage(page, "restart context consumption", () =>
      globalThis.__runtimeExitBootContextProvided__ === true && globalThis.__BRERA_RESTART_CONTEXT__ === undefined);
    await waitForPrompt(page, "Restart");
    assert.equal(await page.locator("#project-select").isHidden(), true);
    assert.equal(await page.locator("#select-extension-label").textContent(), "Native exit extension");
    assert.match(await page.locator("#console").textContent(), /native extension marker/);
    assert.doesNotMatch(await page.locator("#console").textContent(), /native base marker|AFTER_NATIVE_QUIT/);
    assert.ok(await page.evaluate(() => globalThis.__runtimeExitNativeCalls.begin.length > 0));
    assert.deepEqual(await page.evaluate(() => globalThis.__runtimeExitNativeCalls.restart), []);

    const beforeConsumedReload = local.urlRequests.length;
    await reloadWithDiagnostic(page);
    await waitForPage(page, "consumed context stays idle", () =>
      globalThis.__runtimeExitBootContextProvided__ === true &&
      globalThis.__BRERA_RESTART_CONTEXT__ === undefined &&
      document.querySelector("#project-select")?.hidden === false &&
      document.querySelector("#confirm-runtime-exit")?.hidden === true);
    assert.equal(await page.locator("#status").textContent(), "Select a project to start.");
    assert.equal(await page.locator("#select-extension-label").textContent(), "None");
    assert.doesNotMatch(await page.locator("#console").textContent(), /native extension marker/);
    assert.deepEqual(await page.evaluate(() => globalThis.__runtimeExitNativeCalls.restart), []);
    assert.deepEqual(local.urlRequests.slice(beforeConsumedReload), []);
  } finally {
    await local.close();
  }

  const collection = await browser.newPage({ viewport: { width: 1100, height: 740 } });
  try {
    const requests = [];
    await installUrlProvider(collection, requests);
    await gotoWithDiagnostic(collection, html);
    await installNativeBridge(collection);
    await collection.locator("#select-extension-mode-url").click();
    await collection.locator("#extension-url").fill("https://runtime-exit.test/collection/");
    await collection.locator("#apply-extension-url").click();
    await collection.locator("#manage-extensions").click();
    const manager = collection.locator("#extension-manager");
    const a = manager.locator('[data-extension-id="collection-a"] input[type="checkbox"]');
    const b = manager.locator('[data-extension-id="collection-b"] input[type="checkbox"]');
    await a.waitFor();
    await b.uncheck();
    await collection.locator("#extension-apply").click();
    await manager.waitFor({ state: "hidden" });
    await collection.locator("#select-mode-url").click();
    await collection.locator("#source-url").fill("https://runtime-exit.test/collection-project/");
    await collection.locator("#select-url-form").evaluate(form => form.requestSubmit());
    await collection.locator("#start-project").click();
    await waitForPage(collection, "collection input", () => document.querySelector("#status")?.dataset.inputKind === "integer");
    assert.match(await collection.locator("#console").textContent(), /selected a/);
    await collection.locator("#toolbar-select").click();
    await collection.locator("#manage-extensions").click();
    await a.uncheck();
    await b.check();
    await collection.locator("#extension-apply").click();
    await manager.waitFor({ state: "hidden" });
    await collection.locator("#toolbar-select").click();
    assert.match(await collection.locator("#console").textContent(), /selected a/);
    await collection.locator("#command-input").fill("0");
    await collection.locator("#command-input").press("Enter");
    await waitForPrompt(collection, "Restart");
    await collection.locator("#confirm-runtime-exit").click();
    await waitForPage(collection, "collection restart bridge", () => globalThis.__runtimeExitNativeCalls.restart.length === 1);
    const [serialized, nonce] = await collection.evaluate(() => globalThis.__runtimeExitNativeCalls.restart[0]);
    assert.deepEqual(JSON.parse(serialized).extension.packages, [{ path: "a", id: "collection-a", name: "Collection A", priority: 10 }]);
    await collection.addInitScript(({ serialized, nonce }) => {
      globalThis.__BRERA_DESKTOP__ = true;
      globalThis.__BRERA_DESKTOP_NONCE__ = nonce;
      globalThis.__BRERA_RESTART_CONTEXT__ = JSON.parse(serialized);
      globalThis.breraDesktopBeginPage = async () => {};
      globalThis.breraDesktopHeartbeat = async () => {};
      globalThis.breraDesktopEndPage = async () => {};
    }, { serialized, nonce });
    await reloadWithDiagnostic(collection);
    await waitForPage(collection, "collection restart input", () => document.querySelector("#status")?.dataset.inputKind === "integer");
    assert.match(await collection.locator("#console").textContent(), /selected a/);
    assert.doesNotMatch(await collection.locator("#console").textContent(), /selected b/);
  } finally {
    await collection.close();
  }

  const player = await browser.newPage({ viewport: { width: 1100, height: 740 } });
  const playerErrors = [];
  const playerConsoleErrors = [];
  player.__runtimeExitPageErrors = playerErrors;
  player.__runtimeExitConsoleErrors = playerConsoleErrors;
  player.on("pageerror", (error) => playerErrors.push(error.message));
  player.on("console", (message) => {
    if (message.type() === "error") playerConsoleErrors.push(message.text().slice(0, 500));
  });
  try {
    await player.addInitScript(() => {
      globalThis.__BRERA_LAUNCHER__ = true;
      globalThis.__BRERA_DESKTOP__ = false;
    });
    const playerRequests = await installPlayerProvider(player);
    await gotoWithDiagnostic(player, "https://runtime-exit-player.test/player.html");
    await waitForPrompt(player, "Restart");
    assert.match(await player.locator("#console").textContent(), /player restart marker/);
    assert.doesNotMatch(await player.locator("#console").textContent(), /AFTER_PLAYER_RESTART/);
    await player.waitForTimeout(300);
    await waitForPrompt(player, "Restart");
    assert.equal((await player.locator("#console").textContent()).match(/player restart marker/g)?.length, 1);
    await player.evaluate(() => {
      globalThis.__BRERA_DESKTOP_NONCE__ = "runtime-exit-player-test";
      globalThis.__runtimeExitPlayerRestarts = [];
      globalThis.breraDesktopRestart = async (...args) => globalThis.__runtimeExitPlayerRestarts.push(args);
    });
    await player.locator("#confirm-runtime-exit").click();
    await waitForPage(player, "player restart bridge", () => globalThis.__runtimeExitPlayerRestarts.length === 1);
    const [serialized, nonce, pageId] = await player.evaluate(() => globalThis.__runtimeExitPlayerRestarts[0]);
    const context = JSON.parse(serialized);
    assert.equal(nonce, "runtime-exit-player-test");
    assert.equal(typeof pageId, "string");
    assert.deepEqual(context, { project: { kind: "player" }, extension: null, automaticPackages: [], restarted: true });
    assert.equal(await player.evaluate(() => typeof globalThis.breraDesktopBeginPage), "undefined");
    await player.waitForTimeout(100);
    assert.equal(await player.evaluate(() => globalThis.__runtimeExitPlayerRestarts.length), 1);

    await player.addInitScript(({ serialized: restartContext, restartNonce }) => {
      globalThis.__BRERA_LAUNCHER__ = true;
      globalThis.__BRERA_DESKTOP__ = false;
      globalThis.__BRERA_DESKTOP_NONCE__ = restartNonce;
      globalThis.__BRERA_RESTART_CONTEXT__ = JSON.parse(restartContext);
      globalThis.__runtimeExitBootContextProvided__ = true;
      globalThis.__runtimeExitPlayerRestarts = [];
      globalThis.breraDesktopRestart = async (...args) => globalThis.__runtimeExitPlayerRestarts.push(args);
    }, { serialized, restartNonce: nonce });
    await reloadWithDiagnostic(player);
    await waitForPrompt(player, "Restart");
    assert.match(await player.locator("#console").textContent(), /player restart marker/);
    assert.equal(await player.evaluate(() => globalThis.__runtimeExitBootContextProvided__ === true &&
      globalThis.__BRERA_RESTART_CONTEXT__ === undefined), true);

    const beforeConsumedPlayerReload = playerRequests.length;
    await reloadWithDiagnostic(player);
    await waitForPage(player, "consumed player context stays idle", () =>
      globalThis.__runtimeExitBootContextProvided__ === true &&
      globalThis.__BRERA_RESTART_CONTEXT__ === undefined &&
      document.querySelector("#select-folder")?.textContent === "Retry" &&
      document.querySelector("#project-select")?.hidden === false);
    assert.equal(await player.locator("#confirm-runtime-exit").isHidden(), true);
    assert.doesNotMatch(await player.locator("#console").textContent(), /player restart marker/);
    assert.match(await player.locator("#status").textContent(), /restart context|select/i);
    const consumedPlayerPaths = playerRequests.slice(beforeConsumedPlayerReload)
      .map(({ path }) => path)
      .filter((path) => path === "/" || path.startsWith("/ERB/") || path.startsWith("/extension/"));
    assert.deepEqual(consumedPlayerPaths, []);

    const beforeFailureReload = playerRequests.length;
    await player.addInitScript((nonce) => {
      globalThis.__BRERA_LAUNCHER__ = true;
      globalThis.__BRERA_DESKTOP__ = false;
      globalThis.__BRERA_DESKTOP_NONCE__ = nonce;
      globalThis.__BRERA_RESTART_CONTEXT__ = {
        project: { kind: "player" },
        extension: { kind: "url", name: "Stale extension", url: "https://runtime-exit-player.test/extension/" },
        restarted: true,
      };
      globalThis.__runtimeExitBootContextProvided__ = true;
      Object.defineProperty(globalThis, "sessionStorage", {
        configurable: true,
        value: {
          getItem() { throw new DOMException("session storage blocked", "SecurityError"); },
          setItem() { throw new DOMException("session storage blocked", "SecurityError"); },
        },
      });
    }, "runtime-exit-player-storage-failure");
    await reloadWithDiagnostic(player);
    await waitForPage(player, "player storage-failure retry", () =>
      document.querySelector("#select-folder")?.textContent === "Retry" &&
      document.querySelector("#project-select")?.hidden === false);
    assert.match(await player.locator("#status").textContent(), /Cannot consume restart context/);
    assert.equal(await player.locator("#confirm-runtime-exit").isHidden(), true);
    assert.match(await player.locator("#select-extension-label").textContent(), /^None/);
    assert.doesNotMatch(await player.locator("#console").textContent(), /player restart marker/);
    assert.equal(await player.evaluate(() => globalThis.__BRERA_RESTART_CONTEXT__), undefined);
    assert.equal(await player.evaluate(() => globalThis.__runtimeExitNativeCalls?.restart?.length ?? 0), 0);
    const autoLoadedPaths = playerRequests.slice(beforeFailureReload)
      .map(({ path }) => path)
      .filter((path) => path === "/" || path.startsWith("/ERB/") || path.startsWith("/extension/"));
    assert.deepEqual(autoLoadedPaths, []);
  } finally {
    await player.close();
  }

  console.log("runtime exit browser ok");
} finally {
  await browser.close();
  await rm(fixtureRoot, { recursive: true, force: true });
}
