import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { readFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { promisify } from "node:util";

import { launchChromium } from "./lib/browser.mjs";
import { goTestEnvironment, makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const exec = promisify(execFile);
const directory = await makeWorkspaceTemp("brera-player-runtime-");
const htmlPath = join(directory, "brera.html");
const launcherPath = join(directory, "player.html");
const goEnv = await goTestEnvironment(directory, { BRERA_SKIP_BUILD: "0" });

try {
  await exec("go", ["run", "./cmd/brera-gen", "-src", "runtime", "-out", htmlPath], {
    env: goEnv,
  });
  await exec("go", ["run", "./cmd/brera-gen", "-src", "runtime", "-out", launcherPath, "-launcher"], {
    env: { ...goEnv, BRERA_SKIP_BUILD: "1" },
  });
  const [standardHtml, launcherHtml] = await Promise.all([
    readFile(htmlPath, "utf8"),
    readFile(launcherPath, "utf8"),
  ]);
  assert.doesNotMatch(standardHtml, /__BRERA_LAUNCHER__=true/);
  assert.match(launcherHtml, /__BRERA_LAUNCHER__=true/);

  const browser = await launchChromium();
  try {
    const page = await browser.newPage();
    let available = false;
    let compilable = false;
    let sourceRequests = 0;
    let sessionRequests = 0;
    let notifyReconnected;
    const reconnected = new Promise((resolve) => { notifyReconnected = resolve; });
    await page.route("https://launcher.test/**", async (route) => {
      const request = route.request();
      const url = new URL(request.url());
      if (url.pathname === "/games/a%20b/player.html") {
        await route.fulfill({ status: 200, contentType: "text/html", body: launcherHtml });
        return;
      }
      if (request.method() === "GET" && url.pathname === "/games/a%20b/_session") {
        const count = ++sessionRequests;
        await route.fulfill({ status: count === 1 ? 503 : 204 });
        if (count === 2) notifyReconnected();
        return;
      }
      if (request.method() === "PROPFIND" && url.pathname === "/games/a%20b/") {
        await route.fulfill(available ? {
          status: 207,
          contentType: "application/xml",
          body: `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
            <d:response><d:href>/games/a%20b/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            <d:response><d:href>/games/a%20b/.brera-project.msgpack</d:href></d:response>
            <d:response><d:href>/games/a%20b/.brera-project.json</d:href></d:response>
            <d:response><d:href>/games/a%20b/ERB/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            <d:response><d:href>/games/a%20b/extensions/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
          </d:multistatus>`,
        } : { status: 503 });
        return;
      }
      if (request.method() === "PROPFIND" && url.pathname === "/games/a%20b/ERB/") {
        await route.fulfill({
          status: 207,
          contentType: "application/xml",
          body: `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
            <d:response><d:href>/games/a%20b/ERB/MAIN.ERB</d:href></d:response>
          </d:multistatus>`,
        });
        return;
      }
      if (request.method() === "PROPFIND" && url.pathname === "/games/a%20b/extensions/") {
        await route.fulfill({
          status: 207,
          contentType: "application/xml",
          body: `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
            <d:response><d:href>/games/a%20b/extensions/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            <d:response><d:href>/games/a%20b/extensions/addon/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
          </d:multistatus>`,
        });
        return;
      }
      if (request.method() === "PROPFIND" && url.pathname === "/games/a%20b/extensions/addon/") {
        await route.fulfill({
          status: 207,
          contentType: "application/xml",
          body: `<?xml version="1.0"?><d:multistatus xmlns:d="DAV:">
            <d:response><d:href>/games/a%20b/extensions/addon/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
            <d:response><d:href>/games/a%20b/extensions/addon/extension.json</d:href></d:response>
            <d:response><d:href>/games/a%20b/extensions/addon/PATCH.ERB</d:href></d:response>
          </d:multistatus>`,
        });
        return;
      }
      if (url.pathname === "/games/a%20b/extensions/addon/extension.json") {
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({ apiVersion: 1, id: "player-addon", name: "Player addon" }),
        });
        return;
      }
      if (url.pathname === "/games/a%20b/extensions/addon/PATCH.ERB") {
        await route.fulfill({ status: 200, body: 'PATCH("launcher game", "launcher modified")\n@PLAYER_ADDON\nRETURN\n' });
        return;
      }
      if (url.pathname === "/games/a%20b/.brera-project.msgpack") {
        await route.fulfill({ status: 404 });
        return;
      }
      if (url.pathname === "/games/a%20b/.brera-project.json") {
        await route.fulfill({
          status: 200,
          contentType: "application/json",
          body: JSON.stringify({ version: 1, files: ["ERB/OLD.ERB"] }),
        });
        return;
      }
      if (url.pathname === "/games/a%20b/ERB/MAIN.ERB") {
        sourceRequests += 1;
        await route.fulfill({
          status: 200,
          body: compilable
            ? '@SYSTEM_TITLE\nPRINTL "launcher game"\nINPUT\nRETURN\n'
            : '#DIM BROKEN, -1\n@SYSTEM_TITLE\nPRINTL "launcher game"\nRETURN\n',
        });
        return;
      }
      await route.fulfill({ status: 404 });
    });
    await page.goto("https://launcher.test/games/a%20b/player.html?edition=1#start");
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Unable to load game");
    assert.equal(await page.locator("#select-folder").textContent(), "Retry");
    assert.equal(await page.locator("#select-folder").isVisible(), true);
    assert.equal(await page.locator("#select-mode-url").isHidden(), true);
    let reconnectTimeout;
    try {
      await Promise.race([
        reconnected,
        new Promise((_, reject) => {
          reconnectTimeout = setTimeout(() => reject(new Error("launcher session did not reconnect")), 10_000);
        }),
      ]);
    } finally {
      clearTimeout(reconnectTimeout);
    }
    assert.equal(await page.locator("#status").textContent(), "Unable to load game");

    available = true;
    await page.locator("#select-folder").click();
    await page.waitForFunction(() => !document.querySelector(".app")?.classList.contains("loading") &&
      !document.querySelector("#project-select")?.hasAttribute("hidden"));
    assert.ok(sourceRequests > 0);
    assert.equal(await page.locator("#status").textContent(), "Unable to load game");
    assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("idle")), true);
    compilable = true;
    await page.locator("#select-folder").click();
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    assert.match(await page.locator("#console").textContent(), /launcher modified/);
    assert.equal(await page.locator("#project-select").isHidden(), true);
    assert.equal(await page.locator("#toolbar-select").isHidden(), true);
    assert.equal(await page.locator(".app").evaluate((element) => element.classList.contains("input-waiting")), true);
    assert.equal(await page.locator("#input-line").getAttribute("data-runtime-state"), "Waiting");

    const standard = await browser.newPage();
    const standardRequests = [];
    await standard.route("https://standard.test/**", async (route) => {
      standardRequests.push(`${route.request().method()} ${new URL(route.request().url()).pathname}`);
      await route.fulfill({ status: 200, contentType: "text/html", body: standardHtml });
    });
    await standard.goto("https://standard.test/brera.html");
    await standard.waitForTimeout(250);
    assert.equal(await standard.locator("#project-select").isVisible(), true);
    assert.equal(await standard.locator("#editor-source").getAttribute("aria-label"), "Source editor");
    assert.equal(await standard.locator("#editor-source").getAttribute("aria-describedby"), "editor-scene-meta");
    const projectBox = await standard.locator(".project-select-card").boundingBox();
    const extensionBox = await standard.locator("#extension-panel").boundingBox();
    const launchBox = await standard.locator(".project-launch").boundingBox();
    assert.ok(projectBox && launchBox && extensionBox);
    assert.ok(projectBox.x + projectBox.width <= launchBox.x && launchBox.x + launchBox.width <= extensionBox.x);
    assert.ok(Math.abs(launchBox.x * 2 + launchBox.width - standard.viewportSize().width) < 1);
    assert.ok(Math.abs(projectBox.width - extensionBox.width) < 1);
    assert.equal(projectBox.height, extensionBox.height);
    assert.equal(launchBox.height, projectBox.height);
    await standard.setViewportSize({ width: 320, height: 600 });
    const mobilePicker = await standard.evaluate(() => {
      const app = document.querySelector(".app");
      const picker = document.querySelector("#project-select");
      const card = document.querySelector(".project-select-card");
      const settings = document.querySelector("#open-settings");
      if (!(app instanceof HTMLElement) || !(picker instanceof HTMLElement) ||
        !(card instanceof HTMLElement) || !(settings instanceof HTMLElement)) return null;
      const settingsRect = settings.getBoundingClientRect();
      const pickerRect = picker.getBoundingClientRect();
      const cardRect = card.getBoundingClientRect();
      const target = document.elementFromPoint(
        settingsRect.left + settingsRect.width / 2,
        settingsRect.top + settingsRect.height / 2,
      );
      return {
        settingsTarget: target?.id ?? target?.className ?? "",
        pickerTop: pickerRect.top,
        cardTop: cardRect.top,
        cardBottom: cardRect.bottom,
        extensionTop: document.querySelector("#extension-panel").getBoundingClientRect().top,
        pickerBottom: pickerRect.bottom,
        overflowY: getComputedStyle(picker).overflowY,
        scrollable: picker.scrollHeight > picker.clientHeight,
        overflowX: picker.scrollWidth > picker.clientWidth,
      };
    });
    assert.ok(mobilePicker);
    assert.equal(mobilePicker.settingsTarget, "open-settings");
    assert.ok(mobilePicker.cardTop >= mobilePicker.pickerTop);
    assert.equal(mobilePicker.overflowY, "auto");
    assert.equal(mobilePicker.scrollable, true);
    assert.ok(mobilePicker.extensionTop >= mobilePicker.cardBottom);
    assert.equal(mobilePicker.overflowX, false);
    await standard.locator("#open-settings").click();
    assert.equal(await standard.locator("#settings-panel").isVisible(), true);
    await standard.locator("#open-settings").click();
    await standard.locator("#project-select").evaluate((element) => {
      element.scrollTop = element.scrollHeight;
    });
    assert.ok(await standard.locator("#project-select").evaluate((element) => element.scrollTop > 0));
    assert.equal(await standard.locator("#select-extension").isVisible(), true);
    const lowerControls = await standard.locator("#select-extension").boundingBox();
    const scroller = await standard.locator("#project-select").boundingBox();
    assert.ok(
      lowerControls && scroller &&
        lowerControls.y + lowerControls.height <= scroller.y + scroller.height,
      `extension control is outside the picker viewport: ${JSON.stringify({ lowerControls, scroller })}`,
    );
    await standard.setViewportSize({ width: 900, height: 600 });
    await standard.locator("#select-mode-url").press("Enter");
    assert.equal(await standard.locator("#select-mode-url").getAttribute("aria-expanded"), "true");
    assert.equal(await standard.locator("#source-url").evaluate((element) => document.activeElement === element), true);
    assert.equal(await standard.locator("#select-panel-url").isVisible(), true);
    await standard.locator("#source-url").press("Escape");
    assert.equal(await standard.locator("#select-panel-url").isHidden(), true);
    await standard.locator("#select-extension-mode-url").press("Enter");
    assert.equal(await standard.locator("#select-extension-mode-url").getAttribute("aria-expanded"), "true");
    assert.equal(await standard.locator("#extension-url").evaluate(element => document.activeElement === element), true);
    await standard.locator("#extension-url").press("Escape");
    assert.equal(await standard.locator("#select-extension-url-actions").isHidden(), true);
    assert.deepEqual(standardRequests, ["GET /brera.html"]);
    await standard.route("https://project-switch.test/**", async (route) => {
      const { pathname } = new URL(route.request().url());
      const headers = {
        "access-control-allow-origin": "*",
        "access-control-allow-methods": "GET, PROPFIND",
        "access-control-allow-headers": "*",
      };
      if (route.request().method() === "OPTIONS") {
        await route.fulfill({ status: 204, headers });
      } else if (route.request().method() === "PROPFIND") {
        await route.fulfill({ status: 405, headers });
      } else if (pathname.startsWith("/bad/")) {
        await route.fulfill({ status: 404, headers });
      } else if (/^\/(first|second)\/$/.test(pathname)) {
        await route.fulfill({ headers, contentType: "text/html", body: '<a href=".brera-project.json">Index</a><a href="ERB/">ERB</a>' });
      } else if (/^\/(first|second)\/ERB\/$/.test(pathname)) {
        await route.fulfill({ headers, contentType: "text/html", body: '<a href="MAIN.ERB">MAIN.ERB</a>' });
      } else if (pathname.endsWith("/.brera-project.json")) {
        await route.fulfill({ headers, json: { version: 1, files: ["ERB/MAIN.ERB"] } });
      } else if (pathname.endsWith("/ERB/MAIN.ERB")) {
        const name = pathname.split("/")[1];
        await route.fulfill({ headers, body: `@SYSTEM_TITLE\nPRINTL game-${name}\nINPUT\nRETURN\n` });
      } else {
        await route.fulfill({ status: 404, headers });
      }
    });
    const loadProject = async (name) => {
      await standard.locator("#select-mode-url").click();
      await standard.locator("#source-url").fill(`https://project-switch.test/${name}/`);
      await standard.locator("#select-url-form").evaluate((form) => form.requestSubmit());
      await standard.locator("#start-project").click();
    };
    await loadProject("first");
    await standard.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    assert.equal(await standard.locator("#toolbar-select").isVisible(), true);
    await standard.locator("#toolbar-select").click();
    assert.equal(await standard.locator("#project-select").isVisible(), true);
    assert.equal(await standard.locator("#command-input").isDisabled(), true);
    await standard.locator("#source-url").press("Escape");
    assert.equal(await standard.locator("#project-select").isHidden(), true);
    assert.equal(await standard.locator("#command-input").isEnabled(), true);
    assert.match(await standard.locator("#console").textContent(), /game-first/);
    await standard.locator("#toolbar-select").click();
    await standard.evaluate(() => {
      window.showDirectoryPicker = async () => { throw new DOMException("Cancelled", "AbortError"); };
    });
    await standard.locator("#select-folder").click();
    await standard.waitForFunction(() => !document.querySelector("#command-input")?.disabled);
    assert.equal(await standard.locator("#project-select").isHidden(), true);
    assert.match(await standard.locator("#console").textContent(), /game-first/);
    await standard.locator("#toolbar-select").click();
    await loadProject("bad");
    await standard.waitForFunction(() => !document.querySelector("#toolbar-select")?.disabled);
    assert.match(await standard.locator("#console").textContent(), /game-first/);
    assert.equal(await standard.locator("#project-select").isVisible(), true);
    await loadProject("second");
    await standard.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input" &&
      document.querySelector("#console")?.textContent?.includes("game-second"));
    assert.equal(await standard.locator("#project-select").isHidden(), true);
    assert.equal(await standard.locator("#toolbar-select").getAttribute("aria-expanded"), "false");
  } finally {
    await browser.close();
  }
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("player runtime browser ok");
