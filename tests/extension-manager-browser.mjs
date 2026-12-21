import assert from "node:assert/strict";
import { createServer } from "node:http";
import { readFile } from "node:fs/promises";
import { launchChromium } from "./lib/browser.mjs";

const html = await readFile(new URL("../brera.html", import.meta.url));
const server = createServer((_, response) => response.writeHead(200, { "content-type": "text/html" }).end(html));
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.addInitScript(() => {
    window.showDirectoryPicker = async ({ id }) => {
      const root = await navigator.storage.getDirectory();
      return root.getDirectoryHandle(id === "brera-extension" ? "packages" : "project");
    };
  });
  await page.goto(`http://127.0.0.1:${server.address().port}/`);
  await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const project = await root.getDirectoryHandle("project", { create: true });
    const packages = await root.getDirectoryHandle("packages", { create: true });
    const write = async (directory, name, content) => {
      const file = await directory.getFileHandle(name, { create: true });
      const stream = await file.createWritable();
      await stream.write(content);
      await stream.close();
    };
    await write(project, "MAIN.ERB", '#DIM SAVEDATA EXTENSION_TEST_VALUE, 2\n@SYSTEM_TITLE\nPRINTL marker\nCALL CHOICE\nCHKDATA 2\nPRINTFORML SLOT:{RESULT}\nINPUT\nIF RESULT == 2\nLOADDATA 2\nPRINTL load-failed\nINPUT\nRETURN\nENDIF\nEXTENSION_TEST_VALUE:1 = 88\nSAVEDATA 2, "fixture"\nPRINTL saved\nINPUT\nRETURN\n@EVENTLOAD\nPRINTFORML restored:{EXTENSION_TEST_VALUE:1}\nRETURN\n@SHOW_SHOP\nINPUT\nRETURN\n@USERSHOP\nRETURN\n@CHOICE\nPRINTL base\nRETURN\n');
    await write(project, "save02.sav", "original save");
    const first = await packages.getDirectoryHandle("one", { create: true });
    await write(first, "extension.json", JSON.stringify({ apiVersion: 1, id: "one", name: "One", description: "Adds <b>shortcuts</b>.", priority: 10 }));
    await write(first, "FIRST.ERB", 'PATCH("marker", "patched")\n@CHOICE\nPRINTL from-one\nRETURN\n');
    const second = await packages.getDirectoryHandle("two", { create: true });
    await write(second, "extension.json", JSON.stringify({ apiVersion: 1, id: "two", name: "Two", priority: 20 }));
    await write(second, "SECOND.ERB", "@CHOICE\nPRINTL from-two\nRETURN\n");
  });

  const manager = page.locator("#extension-manager");
  const first = manager.locator('[data-extension-id="one"]');
  const second = manager.locator('[data-extension-id="two"]');
  const report = page.locator("#extension-report");
  const managerOpen = async () => {
    await page.locator("#manage-extensions").click();
    await manager.waitFor({ state: "visible" });
    await first.waitFor();
    await second.waitFor();
  };
  const apply = async () => {
    await page.locator("#extension-apply").click();
    await manager.waitFor({ state: "hidden" });
  };
  const openSelection = async () => {
    await page.locator("#toolbar-select").click();
    await page.locator("#select-folder").waitFor({ state: "visible" });
  };
  const ready = () => page.waitForFunction(() =>
    document.querySelector(".app")?.classList.contains("loading") === false &&
    document.querySelector("#status")?.dataset.inputKind === "integer");
  const launch = async () => {
    await page.locator("#select-folder").click();
    await page.locator("#start-project").click();
    await report.waitFor({ state: "visible" });
    assert.match(await report.textContent(), /1 match/i);
    await page.locator("#extension-continue").click();
    await ready();
  };
  await page.locator("#select-extension").click();
  await page.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent !== "None");
  await managerOpen();
  assert.match(await first.textContent(), /Adds <b>shortcuts<\/b>\./);
  await second.locator('input[type="checkbox"]').uncheck();
  await first.locator('input[type="number"]').fill("45");
  await apply();
  await page.reload();
  await page.evaluate(() => {
    const get = IDBObjectStore.prototype.get;
    globalThis.restoreExtensionRead = () => { IDBObjectStore.prototype.get = get; };
    IDBObjectStore.prototype.get = function(key) {
      if (key === "extension-preferences-v1") throw new Error("extension preferences unavailable");
      return get.call(this, key);
    };
  });
  await page.locator("#select-extension").click();
  await page.waitForFunction(() => ["#home-status", "#status"].some(selector => document.querySelector(selector)?.textContent?.includes("extension preferences unavailable")));
  assert.equal(await page.locator("#select-extension-label").textContent(), "None");
  await page.evaluate(() => globalThis.restoreExtensionRead());
  await page.locator("#select-extension").click();
  await page.waitForFunction(() => document.querySelector("#select-extension-label")?.textContent !== "None");
  await managerOpen();
  assert.equal(await second.locator('input[type="checkbox"]').isChecked(), false);
  assert.equal(await first.locator('input[type="number"]').inputValue(), "45");
  await apply();
  await page.locator("#extension-review").check();
  await launch();
  assert.match(await page.locator("#console").textContent(), /patched[\s\S]*from-one[\s\S]*SLOT:4/);
  await page.locator("#command-input").fill("1");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("saved"));
  await openSelection();
  await managerOpen();
  await second.locator('input[type="checkbox"]').check();
  await second.locator('input[type="number"]').fill("5");
  await apply();
  await launch();
  assert.match(await page.locator("#console").textContent(), /from-one[\s\S]*SLOT:0/);
  await openSelection();
  await managerOpen();
  await second.locator('input[type="number"]').fill("60");
  await apply();
  await launch();
  assert.match(await page.locator("#console").textContent(), /from-two/);

  await openSelection();
  const launches = page.locator("#select-recent-launches .select-history-open");
  await launches.filter({ has: page.locator("small", { hasText: /^One$/ }) }).click();
  await report.waitFor({ state: "visible" });
  await page.locator("#extension-continue").click();
  await ready();
  assert.match(await page.locator("#console").textContent(), /from-one/);
  assert.equal(await page.locator("#extension-list .extension-entry").count(), 1);
  await openSelection();
  await page.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const packages = await root.getDirectoryHandle("packages");
    const file = await (await packages.getDirectoryHandle("one")).getFileHandle("FIRST.ERB");
    const stream = await file.createWritable();
    await stream.write('PATCH("absent-marker", "never")\n@CHOICE\nPRINTL from-one\nRETURN\n');
    await stream.close();
  });
  await page.locator("#extension-review").uncheck();
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await report.waitFor({ state: "visible" });
  assert.match(await report.textContent(), /0 matches/i);
  await page.keyboard.press("Escape");
  await report.waitFor({ state: "hidden" });
  await page.locator("#select-folder").waitFor({ state: "visible" });
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await report.waitFor({ state: "visible" });
  await page.locator("#extension-back").click();
  await report.waitFor({ state: "hidden" });
  await page.locator("#select-folder").waitFor({ state: "visible" });
  await page.locator("#clear-extension").click();
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => {
    const text = document.querySelector("#console")?.textContent ?? "";
    return text.includes("marker") && text.includes("base");
  });
  await ready();
  assert.match(await page.locator("#console").textContent(), /marker[\s\S]*base[\s\S]*SLOT:0/);
  await page.locator("#command-input").fill("2");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("restored:88"));

  const combined = await browser.newPage({ viewport: { width: 1360, height: 800 } });
  await combined.addInitScript(() => {
    window.showDirectoryPicker = async ({ id }) => {
      const root = await navigator.storage.getDirectory();
      return root.getDirectoryHandle(id === "brera-extension" ? window.extensionFolder : window.gameFolder);
    };
  });
  await combined.goto(`http://127.0.0.1:${server.address().port}/`);
  await combined.evaluate(async () => {
    const root = await navigator.storage.getDirectory();
    const write = async (directory, name, content) => {
      const file = await directory.getFileHandle(name, { create: true });
      const stream = await file.createWritable();
      await stream.write(content);
      await stream.close();
    };
    for (const [gameName, id] of [["game-a", "auto-a"], ["game-b", "auto-b"]]) {
      const game = await root.getDirectoryHandle(gameName, { create: true });
      await write(game, "MAIN.ERB", '@SYSTEM_TITLE\nPRINTL marker\nCALL AUTO_PRINT\nCALL ORDER\nINPUT\nRETURN\n@AUTO_PRINT\nPRINTL base-auto\nRETURN\n@ORDER\nPRINTL base-order\nRETURN\n');
      await write(game, "emuera.config", "SearchSubdirectory:1\n");
      const extensions = await game.getDirectoryHandle("extensions", { create: true });
      const automatic = await extensions.getDirectoryHandle("auto", { create: true });
      await write(automatic, "extension.json", JSON.stringify({ apiVersion: 1, id, name: id, priority: 5 }));
      await write(automatic, "AUTO.ERB", `@AUTO_PRINT\nPRINTL ${id}\nRETURN\n`);
    }
    for (const [name, id, priority, contents] of [
      ["external-a", "external-a", 10, 'PATCH("marker", "changed")\n@ORDER\nPRINTL first-order\nRETURN\n'],
      ["external-b", "external-b", 20, 'PATCH("changed", "combined")\n@ORDER\nPRINTL second-order\nRETURN\n'],
    ]) {
      const directory = await root.getDirectoryHandle(name, { create: true });
      await write(directory, "extension.json", JSON.stringify({ apiVersion: 1, id, name: id, priority }));
      await write(directory, "PATCH.ERB", contents);
    }
    window.gameFolder = "game-a";
    window.extensionFolder = "external-a";
  });
  const combinedManager = combined.locator("#extension-manager");
  const combinedReport = combined.locator("#extension-report");
  const add = async (name) => {
    await combined.evaluate((folder) => { window.extensionFolder = folder; }, name);
    await combined.locator("#select-extension").click();
    await combined.waitForFunction((count) => document.querySelector("#select-extension-label")?.textContent?.includes(count),
      name === "external-a" ? "external-a" : "2 extensions");
  };
  const waitForGame = () => combined.waitForFunction(() => !document.querySelector(".app")?.classList.contains("loading") &&
      document.querySelector("#status")?.dataset.inputKind === "integer");
  const combinedLaunch = async () => {
    await combined.locator("#extension-review").check();
    await combined.locator("#select-folder").click();
    await combined.locator("#start-project").click();
    await combinedReport.waitFor();
    await combined.locator("#extension-continue").click();
    await waitForGame();
  };
  const edit = async () => {
    await combined.locator("#manage-extensions").click();
    await combinedManager.waitFor({ state: "visible" });
  };
  const applyCombined = async () => {
    await combined.locator("#extension-apply").click();
    await combinedManager.waitFor({ state: "hidden" });
  };
  await add("external-a");
  await add("external-b");
  await combinedLaunch();
  assert.match(await combined.locator("#console").textContent(), /combined[\s\S]*auto-a[\s\S]*second-order/);
  const loaded = combined.locator("#extension-list .extension-entry");
  assert.deepEqual(await loaded.evaluateAll(rows => rows.map(row => row.dataset.package)), ["auto-a", "external-a", "external-b"]);
  await loaded.first().click();
  await combined.locator("#extension-panel #extension-manager").waitFor();
  assert.equal(await combinedManager.locator('[data-extension-id="auto-a"]').count(), 1);
  assert.equal(await combinedManager.locator('[data-extension-id="external-a"]').count(), 1);
  assert.equal(await combinedManager.locator('[data-extension-id="external-b"]').count(), 1);
  await combinedManager.locator('[data-extension-id="external-a"] input[type="number"]').fill("30");
  await combinedManager.locator('[data-extension-id="auto-a"] input[type="checkbox"]').uncheck();
  await applyCombined();
  await combined.locator("#extension-pending").waitFor();
  assert.equal(await loaded.count(), 3);
  assert.equal(await combined.locator("#extension-next .extension-entry").count(), 2);
  combined.once("dialog", dialog => dialog.dismiss());
  await combined.locator("#restart-extensions").click();
  assert.match(await combined.locator("#console").textContent(), /second-order/);
  combined.once("dialog", dialog => dialog.accept());
  await combined.locator("#restart-extensions").click();
  await combinedReport.waitFor();
  await combined.locator("#extension-continue").click();
  await combined.locator("#extension-pending").waitFor({ state: "hidden" });
  await waitForGame();
  assert.equal(await loaded.count(), 2);
  assert.match(await combined.locator("#console").textContent(), /base-auto[\s\S]*first-order/);
  await combined.locator("#toolbar-select").click();
  await edit();
  assert.equal(await combinedManager.locator('[data-extension-id="auto-a"] input[type="checkbox"]').isChecked(), false);
  await combinedManager.locator('[data-extension-id="auto-a"] input[type="checkbox"]').check();
  await combinedManager.locator('[data-extension-id="external-b"]').locator('xpath=ancestor::section[contains(@class,"package-source")]').locator(".package-source-remove").click();
  await applyCombined();
  await combined.evaluate(() => { window.gameFolder = "game-b"; });
  await combinedLaunch();
  const switchedOutput = await combined.locator("#console").textContent();
  assert.match(switchedOutput, /changed[\s\S]*auto-b[\s\S]*first-order/);
  assert.doesNotMatch(switchedOutput, /auto-a|second-order/);
  await combined.locator("#toolbar-select").click();
  await edit();
  assert.equal(await combinedManager.locator('[data-extension-id="auto-a"]').count(), 0);
  assert.equal(await combinedManager.locator('[data-extension-id="auto-b"]').count(), 1);
  assert.equal(await combinedManager.locator('[data-extension-id="external-b"]').count(), 0);
  await combined.locator("#extension-cancel").click();
  await combined.close();
} finally {
  await browser.close();
  await new Promise((resolve) => server.close(resolve));
}
console.log("extension manager browser ok");
