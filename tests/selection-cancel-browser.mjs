import assert from "node:assert/strict";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
const cors = {
  "access-control-allow-origin": "*",
  "access-control-allow-methods": "GET, HEAD, OPTIONS, PROPFIND",
  "access-control-allow-headers": "*",
};
const source = `@SYSTEM_TITLE
PRINTL old-game
TINPUT 5000, 7, 1, "expired"
PRINTFORML input={RESULT}
INPUT
PRINTSL LOADTEXT("held.txt")
PRINTL after-held
INPUT
PRINTFORML final={RESULT}
INPUT
RETURN
`;
const pending = new Map();
let releaseHeldRead = null;
let heldReadReleased = false;
let resolveHeldReadStarted;
const heldReadStarted = new Promise((resolve) => { resolveHeldReadStarted = resolve; });

try {
  const page = await browser.newPage({ viewport: { width: 1280, height: 800 } });
  await page.route("https://fixture.invalid/**", async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const path = url.pathname;
    if (request.method() === "OPTIONS") {
      await route.fulfill({ status: 204, headers: cors });
      return;
    }
    if (request.method() === "PROPFIND") {
      if (["/slow-a/", "/slow-b/", "/slow-c/"].includes(path)) {
        await new Promise((resolve) => pending.set(path, async () => {
          pending.delete(path);
          try { await route.fulfill({ status: 405, headers: cors }); } catch {}
          resolve();
        }));
        return;
      }
      await route.fulfill({ status: 405, headers: cors });
      return;
    }
    if (request.method() !== "GET") {
      await route.fulfill({ status: 405, headers: cors });
      return;
    }
    if (path === "/game/held.txt") {
      resolveHeldReadStarted();
      await new Promise((resolve) => {
        releaseHeldRead = async () => {
          if (heldReadReleased) return;
          heldReadReleased = true;
          try {
            await route.fulfill({
              status: 200,
              headers: { ...cors, "content-type": "text/plain" },
              body: "held text",
            });
          } catch {}
          resolve();
        };
      });
      return;
    }
    if (path === "/slow-extension/") {
      await new Promise((resolve) => pending.set(path, async () => {
        pending.delete(path);
        try {
          await route.fulfill({
            status: 200,
            headers: { ...cors, "content-type": "text/html" },
            body: '<a href="extension.json">extension.json</a>',
          });
        } catch {}
        resolve();
      }));
      return;
    }
    const headers = { ...cors, "content-type": "text/html" };
    if (path === "/game/") {
      await route.fulfill({
        status: 200,
        headers,
        body: '<a href=".brera-project.json">Index</a><a href="ERB/">ERB</a><a href="held.txt">held.txt</a>',
      });
      return;
    }
    if (path === "/game/ERB/") {
      await route.fulfill({ status: 200, headers, body: '<a href="MAIN.ERB">MAIN.ERB</a>' });
      return;
    }
    if (path === "/game/.brera-project.json") {
      await route.fulfill({
        status: 200,
        headers: { ...cors, "content-type": "application/json" },
        body: JSON.stringify({ version: 1, files: ["ERB/MAIN.ERB", "held.txt"] }),
      });
      return;
    }
    if (path === "/game/ERB/MAIN.ERB") {
      await route.fulfill({ status: 200, headers: { ...cors, "content-type": "text/plain" }, body: source });
      return;
    }
    await route.fulfill({ status: 404, headers });
  });
  await page.goto(new URL("../brera.html", import.meta.url).href);

  const waitStatus = (text) => page.waitForFunction(
    (expected) => document.querySelector("#status")?.textContent === expected,
    text,
  );
  const submitUrl = async (url) => {
    await page.locator("#select-mode-url").click();
    await page.locator("#source-url").fill(url);
    await page.locator("#select-url-form").evaluate((form) => form.requestSubmit());
  };
  const releaseProbe = async (path) => {
    await pending.get(path)?.();
  };
  const waitPending = async (path) => {
    for (let attempt = 0; attempt < 100 && !pending.has(path); attempt += 1) {
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert.equal(pending.has(path), true, `probe did not start: ${path}`);
  };

  await submitUrl("https://fixture.invalid/game/");
  await page.locator("#start-project").click();
  await waitStatus("Waiting input");
  assert.match(await page.locator("#console").innerText(), /old-game/);
  await page.locator("#toolbar-select").click();
  const countdown = () => page.locator("#console .line").filter({ hasText: /^Remaining \d+\.\d$/u }).last().textContent();
  await page.waitForTimeout(150);
  const remaining = await countdown();
  assert.match(remaining, /^Remaining \d+\.\d$/u);
  await page.waitForTimeout(350);
  assert.equal(await countdown(), remaining, "Home must freeze the visible countdown");
  assert.doesNotMatch(await page.locator("#console").textContent(), /expired/);
  await submitUrl("https://fixture.invalid/game/");
  await page.waitForFunction(() => document.querySelector("#home-status")?.textContent === "Ready to start.");
  await page.waitForFunction(() => document.querySelector("#toolbar-select")?.disabled === false);
  await page.locator("#installed-extensions").click();
  await page.locator("#extension-manager").waitFor({ state: "visible" });
  await page.waitForTimeout(5_200);
  await page.locator("#extension-cancel").click();
  assert.equal(await countdown(), remaining, "selecting another project must keep the old game paused");
  assert.doesNotMatch(await page.locator("#console").textContent(), /expired/);
  await page.locator("#toolbar-select").click();
  await page.waitForFunction(() => !document.querySelector("#command-input")?.disabled);
  await page.waitForFunction((value) =>
    [...document.querySelectorAll("#console .line")].some(line => /^Remaining \d+\.\d$/u.test(line.textContent ?? "") && line.textContent !== value),
  remaining);
  await page.locator("#command-input").fill("42");
  await page.locator("#toolbar-select").click();
  await submitUrl("https://fixture.invalid/slow-a/");
  await waitPending("/slow-a/");
  await page.waitForFunction(() => document.querySelector("#cancel-project-selection")?.offsetParent !== null);
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  await page.evaluate(() => {
    document.querySelector("#source-url").value = "https://fixture.invalid/slow-b/";
    document.querySelector("#select-url-form").requestSubmit();
  });
  await waitPending("/slow-b/");
  await page.waitForFunction(() => document.querySelector("#cancel-project-selection")?.offsetParent !== null);
  await page.waitForTimeout(5_200);
  assert.doesNotMatch(await page.locator("#console").textContent(), /expired/);
  await releaseProbe("/slow-a/");
  await page.waitForTimeout(100);
  assert.match(await page.locator("#console").textContent(), /old-game/);

  await page.waitForFunction(() => document.querySelector("#cancel-project-selection")?.offsetParent !== null);
  await page.locator("#cancel-project-selection").click();
  await releaseProbe("/slow-b/");
  await waitStatus("Waiting input");
  assert.equal(await page.locator("#command-input").isDisabled(), false);
  assert.equal(await page.locator("#command-input").inputValue(), "42");
  await page.locator("#command-input").fill("9");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("input=9"));
  assert.doesNotMatch(await page.locator("#console").innerText(), /expired/);

  await page.locator("#command-input").fill("1");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await Promise.race([
    heldReadStarted,
    new Promise((_, reject) => setTimeout(() => reject(new Error("held LOADTEXT read did not start")), 5_000)),
  ]);
  await page.waitForFunction(() => document.querySelector("#command-input")?.disabled === true);
  assert.doesNotMatch(await page.locator("#console").innerText(), /after-held/);

  await page.locator("#toolbar-select").click();
  await submitUrl("https://fixture.invalid/slow-c/");
  await waitPending("/slow-c/");
  await page.waitForFunction(() => document.querySelector("#cancel-project-selection")?.offsetParent !== null);
  await page.locator("#cancel-project-selection").click();
  await page.waitForFunction(() => document.querySelector("#cancel-project-selection")?.hidden === true, null, { timeout: 5_000 });
  assert.equal(await page.locator("#toolbar-select").isDisabled(), false);
  assert.equal(await page.locator("#command-input").isDisabled(), true);
  assert.equal(heldReadReleased, false, "selection cancel released the old host read");
  await releaseProbe("/slow-c/");
  await releaseHeldRead?.();
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("after-held"));
  assert.match(await page.locator("#console").innerText(), /held text/);
  await waitStatus("Waiting input");
  assert.equal(await page.locator("#command-input").isDisabled(), false);
  await page.locator("#command-input").fill("9");
  await page.locator("#input-line").evaluate((form) => form.requestSubmit());
  await page.waitForFunction(() => document.querySelector("#console")?.textContent.includes("final=9"));
  assert.doesNotMatch(await page.locator("#console").innerText(), /expired/);

  await page.locator("#toolbar-select").click();
  await page.locator("#select-extension-mode-url").click();
  await page.locator("#extension-url").fill("https://fixture.invalid/slow-extension/");
  await page.locator("#apply-extension-url").click();
  await waitPending("/slow-extension/");
  await page.waitForFunction(() => document.querySelector("#cancel-extension-selection")?.offsetParent !== null);
  await page.locator("#cancel-extension-selection").click();
  await releaseProbe("/slow-extension/");
  await page.waitForTimeout(100);
  assert.equal(await page.locator("#select-extension-label").textContent(), "None");
  await page.locator("#toolbar-select").click();
  assert.match(await page.locator("#console").innerText(), /input=9/);

  await page.reload();
  await page.evaluate(() => {
    window.showDirectoryPicker = () => new Promise(() => {});
  });
  await page.locator("#select-folder").click();
  await page.waitForFunction(() => document.querySelector("#cancel-project-selection")?.offsetParent !== null);
  await page.locator("#cancel-project-selection").click();
  assert.equal(await page.locator("#project-select").isVisible(), true);
  assert.equal(await page.locator("#status").textContent(), "Select a project to start.");
  for (const command of ['GCREATEFROMFILE 1, "img0000.png", 1', "GLOAD 1, 0"]) {
    await replaceDuringGraphicsRead(command);
  }
} finally {
  await browser.close();
}

console.log("selection cancel browser ok");

async function replaceDuringGraphicsRead(command) {
  const page = await browser.newPage();
  let releaseRead;
  let readStarted;
  const started = new Promise(resolve => { readStarted = resolve; });
  const image = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64");
  try {
    await page.route("https://graphics.invalid/**", async route => {
      const request = route.request();
      const path = new URL(request.url()).pathname;
      if (request.method() === "OPTIONS") return route.fulfill({ status: 204, headers: cors });
      if (request.method() !== "GET") return route.fulfill({ status: 405, headers: cors });
      if (path === "/old/img0000.png" || path === "/old/sav/img0000.png") {
        readStarted();
        await new Promise(resolve => {
          releaseRead = async () => {
            try { await route.fulfill({ status: 200, headers: cors, contentType: "image/png", body: image }); } catch {}
            resolve();
          };
        });
        return;
      }
      const old = path.startsWith("/old/");
      if (path.endsWith("/.brera-project.json")) {
        return route.fulfill({ status: 200, headers: cors, contentType: "application/json",
          body: JSON.stringify({ version: 1, files: old ? ["MAIN.ERB", "img0000.png", "sav/img0000.png"] : ["MAIN.ERB"] }) });
      }
      if (path.endsWith("/MAIN.ERB")) {
        return route.fulfill({ status: 200, headers: cors, contentType: "text/plain",
          body: old ? `@SYSTEM_TITLE\nINPUT\nSETTEXTBOX "old-draft"\n${command}\nPRINTL old-image-finished\nINPUT\nRETURN\n`
            : "@SYSTEM_TITLE\nPRINTL new-game\nPRINTSL GETTEXTBOX()\nINPUT\nRETURN\n" });
      }
      if (path === "/old/" || path === "/new/") {
        return route.fulfill({ status: 200, headers: cors, contentType: "text/html",
          body: '<a href=".brera-project.json">Index</a><a href="MAIN.ERB">MAIN.ERB</a><a href="img0000.png">Image</a><a href="sav/">sav</a>' });
      }
      if (path === "/old/sav/") {
        return route.fulfill({ status: 200, headers: cors, contentType: "text/html", body: '<a href="img0000.png">Image</a>' });
      }
      return route.fulfill({ status: 404, headers: cors });
    });
    await page.goto(new URL("../brera.html", import.meta.url).href);
    const select = async name => {
      await page.locator("#select-mode-url").click();
      await page.locator("#source-url").fill(`https://graphics.invalid/${name}/`);
      await page.locator("#select-url-form").evaluate(form => form.requestSubmit());
    };
    await select("old");
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input");
    await page.locator("#command-input").fill("1");
    await page.locator("#input-line").evaluate(form => form.requestSubmit());
    let timer;
    try {
      await Promise.race([started, new Promise((_, reject) => {
        timer = setTimeout(() => reject(new Error(`graphics read did not start: ${command}`)), 10_000);
      })]);
    } finally { clearTimeout(timer); }
    await page.locator("#toolbar-select").click();
    await select("new");
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Waiting input"
      && document.querySelector("#console")?.textContent.includes("new-game"), null, { timeout: 10_000 });
    assert.equal(await page.locator("#command-input").inputValue(), "");
    assert.doesNotMatch(await page.locator("#console").innerText(), /old-draft/);
    await releaseRead();
    releaseRead = null;
    assert.doesNotMatch(await page.locator("#console").innerText(), /old-image-finished/);
  } finally {
    await releaseRead?.();
    await page.close();
  }
}
