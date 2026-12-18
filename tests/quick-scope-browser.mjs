import assert from "node:assert/strict";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
const page = await browser.newPage();
let extra = false;
try {
  await page.route("https://era.test/game/**", async (route) => {
    const { pathname } = new URL(route.request().url());
    if (route.request().method() === "PROPFIND") return route.fulfill({ status: 405 });
    if (pathname === "/game/") return route.fulfill({ status: 200, body: '<a href="ERB/">ERB</a>' });
    if (pathname === "/game/ERB/") {
      const extraFile = extra ? '<a href="ZZZ.ERB">ZZZ</a>' : "";
      return route.fulfill({ status: 200, body: `<a href="MAIN.ERB">MAIN</a>${extraFile}` });
    }
    if (pathname.endsWith("/MAIN.ERB")) {
      return route.fulfill({ status: 200, body: "@SYSTEM_TITLE\nPRINTL READY\nINPUT\nRETURN\n" });
    }
    if (pathname.endsWith("/ZZZ.ERB")) return route.fulfill({ status: 200, body: "; empty source\n" });
    return route.fulfill({ status: 404 });
  });

  const launch = async () => {
    await page.goto(new URL("../brera.html", import.meta.url).href);
    await page.locator("#select-mode-url").click();
    await page.locator("#source-url").fill("https://era.test/game/");
    await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer", null, { timeout: 90_000 });
  };

  await launch();
  await page.locator("#open-settings").click();
  await page.locator("#setting-hot-reload").uncheck();
  await page.locator("#setting-quick-save-mode").selectOption("browser");
  await page.locator("#open-settings").click();
  await page.locator("#quick-save").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.startsWith("Quick saved"), null, { timeout: 30_000 });

  extra = true;
  await launch();
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.textContent?.includes("quick save belongs to a different project or extension"), null, { timeout: 30_000 });
  assert.match(await page.locator("#status").textContent(), /quick save belongs to a different project or extension/);

  extra = false;
  await launch();
  await page.locator("#quick-load").click();
  await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.startsWith("Quick loaded"), null, { timeout: 30_000 });
  assert.match(await page.locator("#status").getAttribute("data-notice"), /^Quick loaded/);
} finally {
  await browser.close();
}

console.log("quick save source scope browser ok");
