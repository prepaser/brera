import assert from "node:assert/strict";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.evaluate(() => {
    const observations = { source: 0, resource: 0, resourceText: "initial" };
    window.breraResourcePollFixture = observations;
    const source = {
      kind: "file",
      name: "MAIN.ERB",
      async getFile() {
        observations.source += 1;
        return new File(["@SYSTEM_TITLE\nPRINTL Ready\nINPUT\nRETURN\n"], this.name);
      },
    };
    const resource = {
      kind: "file",
      name: "watch.txt",
      async getFile() {
        observations.resource += 1;
        return new File([observations.resourceText], this.name);
      },
    };
    function directory(name, entries) {
      const handle = (path, kind) => {
        const entry = entries.find((value) => value.name === path && value.kind === kind);
        if (!entry) throw new DOMException(path, "NotFoundError");
        return entry;
      };
      return {
        kind: "directory",
        name,
        async getFileHandle(path) { return handle(path, "file"); },
        async getDirectoryHandle(path) { return handle(path, "directory"); },
        async *entries() { for (const entry of entries) yield [entry.name, entry]; },
      };
    }
    const root = directory("local-poll", [source, directory("resources", [resource])]);
    window.showDirectoryPicker = async () => root;
  });
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload-poll").fill("1");
  await page.locator("#setting-local-resource-poll").fill("120");
  await page.locator("#setting-hot-reload").check();
  await page.locator("#open-settings").click();
  await page.locator("#select-folder").click();
  await page.locator("#start-project").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
  await page.locator("#hot-reload-toggle").waitFor({ state: "visible" });
  const initial = await page.evaluate(() => ({ ...window.breraResourcePollFixture }));
  assert.ok(initial.resource > 0);
  await page.evaluate(() => { window.breraResourcePollFixture.resourceText = "changed"; });
  await page.waitForFunction((source) => window.breraResourcePollFixture.source >= source + 2, initial.source);
  assert.equal(await page.evaluate(() => window.breraResourcePollFixture.resource), initial.resource);

  await page.locator("#open-settings").click();
  await page.locator("#setting-local-resource-poll").fill("1");
  await page.locator("#setting-local-resource-poll").dispatchEvent("change");
  await page.locator("#open-settings").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Resources reloaded");
  assert.ok(await page.evaluate(() => window.breraResourcePollFixture.resource) > initial.resource + 1);
} finally {
  await browser.close();
}

console.log("local resource poll cadence ok");
