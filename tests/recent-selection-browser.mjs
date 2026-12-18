import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";

import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  let extensionAvailable = true;
  let extensionBroken = false;
  const requests = [];
  const headers = {
    "access-control-allow-origin": "*",
    "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND",
    "access-control-allow-headers": "*",
  };
  await page.route("https://recent.test/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    requests.push(`${request.method()} ${url.pathname}`);
    if (request.method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers });
      return;
    }
    if (request.method() === "PROPFIND") {
      await route.fulfill({ status: 405, headers });
      return;
    }
    if (url.pathname.startsWith("/extension/") && !extensionAvailable) {
      await route.fulfill({ status: 404, headers });
      return;
    }
    const bodies = {
      "/base/": '<a href="TEST.ERB">TEST.ERB</a>',
      "/base/TEST.ERB": '@SYSTEM_TITLE\nPRINTL "Recent base"\nINPUT\nPRINTFORML selected={RESULT}\nRETURN\n',
      "/extension/": '<a href="extension.json">extension.json</a><a href="PATCH.ERB">PATCH.ERB</a>',
      "/extension/extension.json": JSON.stringify({
        apiVersion: 1,
        id: "recent-extension",
        name: "Recent extension",
        targets: ["*"],
      }),
      "/extension/PATCH.ERB": extensionBroken ? "#FUNCTION\n@BROKEN\nRETURN\n" : 'PATCH("Recent base", "Recent patched")\n@RECENT_EXTENSION\nRETURN\n',
    };
    const body = bodies[url.pathname];
    await route.fulfill({
      status: body === undefined ? 404 : 200,
      headers,
      contentType: url.pathname.endsWith("/") ? "text/html" : "text/plain",
      body: body ?? "",
    });
  });

  await page.goto(new URL("../brera.html", import.meta.url).href);

  const selectProjectUrl = async () => {
    if (await page.locator("#project-select").isHidden()) await page.locator("#toolbar-select").click();
    await page.locator("#select-mode-url").click();
  };
  const loadProject = async (value = "https://recent.test/base/") => {
    await selectProjectUrl();
    await page.locator("#source-url").fill(value);
    await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
    await page.locator("#start-project").click();
    await page.locator("#project-select").waitFor({ state: "hidden" });
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  };
  const openExtensionUrl = async () => {
    if (await page.locator("#project-select").isHidden()) await page.locator("#toolbar-select").click();
    await page.locator("#select-extension-mode-url").click();
    await page.locator("#extension-url").fill("https://recent.test/extension/");
    await page.locator("#apply-extension-url").click();
    try {
      await page.waitForFunction(() => /Recent extension(?: \(pending\))?/.test(document.querySelector("#select-extension-label")?.textContent ?? ""));
    } catch (error) {
      console.error(await page.evaluate(() => ({
        status: document.querySelector("#status")?.textContent,
        label: document.querySelector("#select-extension-label")?.textContent,
        recent: document.querySelector("#select-recent")?.textContent,
      })));
      throw error;
    }
  };
  const openRecentProject = async () => {
    if (await page.locator("#project-select").isHidden()) await page.locator("#toolbar-select").click();
    await page.locator("#select-recent-projects .select-history-open").first().click();
  };

  await loadProject();
  assert.match(await page.locator("#console").textContent(), /Recent base/);
  assert.equal(await page.locator("#select-extension-label").textContent(), "None");
  await loadProject("https://recent.test/base/?token=secret#scene");
  await page.waitForFunction(() => document.querySelectorAll("#select-recent-projects .select-history-open").length === 2);
  await page.locator("#toolbar-select").click();
  const rememberedUrls = await page.locator("#select-recent-projects .select-history-open").evaluateAll((buttons) =>
    buttons.map((button) => ({ text: button.textContent, title: button.title, label: button.getAttribute("aria-label") })),
  );
  assert.equal(rememberedUrls.length, 2);
  assert.equal(new Set(rememberedUrls.map(({ title }) => title)).size, 2);
  for (const entry of rememberedUrls) {
    assert.doesNotMatch(`${entry.text} ${entry.title} ${entry.label}`, /user|secret|token|scene/);
    assert.match(entry.title, /URL · https:\/\/recent\.test\/base\/ \[ref [0-9a-f]{8}\]/);
  }
  await page.locator("#toolbar-select").click();
  await page.waitForFunction(() => document.querySelector("#select-recent-projects .select-history-open") !== null);

  await openExtensionUrl();
  assert.equal(await page.locator("#select-extension-label").textContent(), "Recent extension (pending)");

  // Selecting a recent project preserves the independently selected extension.
  await openRecentProject();
  assert.equal(await page.locator("#project-select").isVisible(), true);
  assert.equal(await page.locator("#select-extension-label").textContent(), "Recent extension (pending)");
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  assert.match(await page.locator("#console").textContent(), /Recent patched/);
  assert.equal(await page.locator("#select-extension-label").textContent(), "Recent extension");

  // Saved combinations start immediately and replace the active extension selection.
  await page.reload();
  await page.waitForFunction(() => document.querySelectorAll("#select-recent-launches .select-history-open").length >= 2);
  const launches = page.locator("#select-recent-launches .select-history-open");
  const withExtension = launches.filter({ hasNotText: "No external extensions" });
  const withoutExtension = launches.filter({ hasText: "No external extensions" });
  assert.match(await withExtension.first().textContent(), /base[\s\S]*extension/);
  await withExtension.first().click();
  await page.locator("#project-select").waitFor({ state: "hidden" });
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  assert.match(await page.locator("#console").textContent(), /Recent patched/);
  await page.locator("#toolbar-select").click();
  await withoutExtension.first().click();
  await page.locator("#project-select").waitFor({ state: "hidden" });
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  assert.match(await page.locator("#console").textContent(), /Recent base/);
  assert.equal(await page.locator("#select-extension-label").textContent(), "None");
  await page.locator("#toolbar-select").click();
  await page.locator("#clear-launch-history").click();
  await page.locator("#select-recent-launches").waitFor({ state: "hidden" });
  assert.ok(await page.locator("#select-recent-projects .select-history-open").count() > 0);
  assert.equal(await page.locator("#select-recent-extensions .select-history-open").count(), 1);

  // Each history can be selected independently after a reload.
  await page.reload();
  await page.waitForFunction(() => document.querySelector("#select-recent-projects .select-history-open") !== null);
  assert.equal(await page.locator("#select-recent-projects .select-history-open").first().textContent(), "base");
  assert.equal(await page.locator("#select-recent-extensions .select-history-open").first().textContent(), "extension");
  requests.length = 0;
  await openRecentProject();
  assert.equal(await page.locator("#project-select").isVisible(), true);
  assert.ok(!requests.includes("GET /extension/"), "selecting a project must not reopen extensions");
  await page.locator("#select-recent-extensions .select-history-open").first().click();
  await page.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent === "Recent extension");
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
  assert.match(await page.locator("#console").textContent(), /Recent patched/);
  assert.equal(await page.locator("#select-extension-label").textContent(), "Recent extension");

  extensionBroken = true;
  await openExtensionUrl();
  await page.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent === "Recent extension (pending)");
  await selectProjectUrl();
  await page.locator("#source-url").fill("https://recent.test/base/");
  await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("E_DIRECTIVE_SCOPE"));
  assert.equal(await page.locator("#select-extension-label").textContent(), "Recent extension (pending)");
  assert.match(await page.locator("#console").textContent(), /Recent patched/);
  extensionBroken = false;
  await loadProject();
  assert.equal(await page.locator("#select-extension-label").textContent(), "Recent extension");

  // A missing remembered extension leaves the current game and history intact.
  await page.locator("#toolbar-select").click();
  extensionAvailable = false;
  requests.length = 0;
  const recentLabel = await page.locator("#select-recent-extensions .select-history-open").first().textContent();
  await page.locator("#select-recent-extensions .select-history-open").first().click();
  await page.locator("#home-status").filter({ hasText: /no extension packages/i }).waitFor();
  assert.ok(requests.includes("GET /extension/"), `missing extension was not requested: ${requests.join(", ")}`);
  assert.match(await page.locator("#console").textContent(), /Recent patched/);
  assert.equal(await page.locator("#select-recent-extensions .select-history-open").first().textContent(), recentLabel);
  await page.locator("#toolbar-select").click();
  await page.waitForFunction(() => document.querySelector("#command-input")?.disabled === false);
  await page.locator("#command-input").fill("7");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("selected=7"));

  await page.locator("#toolbar-select").click();
  await page.locator("#clear-selection-history").click();
  await page.locator("#select-recent-projects").waitFor({ state: "hidden" });
  assert.equal(await page.locator("#select-recent-projects .select-history-open").count(), 0);
  assert.equal(await page.locator("#select-recent-extensions .select-history-open").count(), 1);
  assert.ok(await launches.count() > 0);
  await page.locator("#clear-extension-history").click();
  await page.locator("#select-recent-extensions").waitFor({ state: "hidden" });
  assert.equal(await page.locator("#select-recent-extensions .select-history-open").count(), 0);
  assert.ok(await launches.count() > 0);
  await page.locator("#clear-launch-history").click();
  await page.locator("#select-recent-launches").waitFor({ state: "hidden" });
  assert.equal(await launches.count(), 0);

  // Persist real OPFS directory handles, not mock objects, across a page reload.
  const localPage = await browser.newPage();
  const localNames = {
    projectName: `recent-project-${crypto.randomUUID()}`,
    extensionName: `recent-extension-${crypto.randomUUID()}`,
  };
  try {
    const html = await readFile(new URL("../brera.html", import.meta.url), "utf8");
    await localPage.route("https://recent-local.test/**", (route) =>
      route.fulfill({ status: 200, contentType: "text/html", body: html }));
    await localPage.goto("https://recent-local.test/");
    await localPage.evaluate(async ({ projectName, extensionName }) => {
      const storage = await navigator.storage.getDirectory();
      const library = await storage.getDirectoryHandle("Games", { create: true });
      const group = await library.getDirectoryHandle("Group", { create: true });
      const project = await group.getDirectoryHandle(projectName, { create: true });
      const extension = await storage.getDirectoryHandle(extensionName, { create: true });
      const write = async (root, path, text) => {
        const file = await root.getFileHandle(path, { create: true });
        const writable = await file.createWritable();
        await writable.write(text);
        await writable.close();
      };
      const source = await project.getDirectoryHandle("Erb", { create: true });
      await write(source, "MAIN.ERB", '@SYSTEM_TITLE\nPRINTL "OPFS base"\nINPUT\nRETURN\n');
      for (const name of ["Other", "extensions", "sav", ".hidden"]) {
        const child = await library.getDirectoryHandle(name, { create: true });
        await write(child, "MAIN.ERB", "@SYSTEM_TITLE\nPRINTL wrong-game\nINPUT\nRETURN\n");
      }
      await write(extension, "extension.json", JSON.stringify({
        apiVersion: 1, id: "opfs-extension", name: "OPFS extension", targets: ["*"],
      }));
      await write(extension, "PATCH.ERB", 'PATCH("OPFS base", "OPFS patched")\n@OPFS_EXTENSION\nRETURN\n');
      const grants = globalThis.FileSystemDirectoryHandle?.prototype;
      if (!grants) throw new Error("File System Access API is unavailable");
      Object.defineProperty(grants, "requestPermission", {
        configurable: true,
        value: async () => "granted",
      });
      globalThis.showDirectoryPicker = async ({ id }) => id.includes("extension") ? extension : library;
    }, localNames);
    await localPage.locator("#select-extension").click();
    await localPage.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent === "OPFS extension");
    await localPage.locator("#select-folder").click();
    const filter = localPage.locator("#game-filter");
    await filter.waitFor();
    assert.deepEqual(await localPage.locator("#game-list .game-choice").allTextContents(), [`Group/${localNames.projectName}`, "Other"]);
    await filter.fill("GROUP/");
    await filter.press("Enter");
    await localPage.locator("#start-project").click();
    await localPage.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    assert.match(await localPage.locator("#console").textContent(), /OPFS patched/);
    await localPage.locator("#toolbar-select").click();
    await localPage.locator("#select-folder").click();
    await filter.waitFor();
    await filter.press("Escape");
    await localPage.waitForFunction(() => document.querySelector("#command-input")?.disabled === false);
    assert.match(await localPage.locator("#console").textContent(), /OPFS patched/);
    await localPage.waitForFunction(() => document.querySelector("#select-recent-projects .select-history-open") !== null);
    await localPage.reload();
    await localPage.waitForFunction(() => document.querySelector("#select-recent-projects .select-history-open") !== null);
    await localPage.locator("#select-recent-projects .select-history-open").first().click();
    await localPage.locator("#select-recent-extensions .select-history-open").first().click();
    await localPage.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent === "OPFS extension");
    await localPage.locator("#start-project").click();
    await localPage.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    assert.match(await localPage.locator("#console").textContent(), /OPFS patched/);
  } finally {
    await localPage.close();
  }
} finally {
  await browser.close();
}

console.log("recent selection browser ok");
