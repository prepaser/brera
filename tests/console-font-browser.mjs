import assert from "node:assert/strict";
import { readFile, mkdir } from "node:fs/promises";
import { build } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

const fontBuffer = await readFile("runtime/fonts/brera-era-mono.woff2");
const browser = await launchChromium();
await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/console-font-test.js";
await build({ stdin: { contents: 'export {ConsoleRenderer} from "./web/runtime/console-model.ts"; export {HtmlLayoutService} from "./web/runtime/html-layout.ts";', resolveDir: process.cwd() }, bundle: true, format: "iife", globalName: "FontTest", outfile: bundle });

async function checkRendering(page, expectedFamily = null) {
  await page.addScriptTag({ path: bundle });
  const result = await page.evaluate(async () => {
    const element = document.createElement("section");
    element.className = "console emuera-sized";
    element.style.cssText = 'position:fixed;left:-10000px;visibility:hidden;--emuera-window-width:600px;--emuera-window-height:100px;--emuera-font-size:18px;--emuera-line-height:18px;--emuera-font-family:monospace';
    document.body.append(element);
    const layout = new FontTest.HtmlLayoutService(element);
    try {
      new FontTest.ConsoleRenderer(element).render([{id:1,text:"iiiiiiii",alignment:"LEFT",single:false,noBreak:false,transient:false,segments:[{text:"iiiiiiii",font:"Arial"}]}]);
      const span = element.querySelector("span");
      const style = getComputedStyle(span);
      return { family:style.fontFamily, size:style.fontSize, lineHeight:style.lineHeight,
        explicit:(await layout.layout("<nobr><font face='serif'>iiiiiiii</font></nobr>","length",1)).integer,
        inherited:(await layout.layout("<nobr>iiiiiiii</nobr>","length",1)).integer };
    } finally { layout.dispose(); element.remove(); }
  });
  assert.equal(result.size, "18px");
  assert.equal(result.lineHeight, "18px");
  if (expectedFamily) {
    assert.ok(result.family.includes(expectedFamily), JSON.stringify(result));
    assert.equal(result.family.includes("Arial"), false, "game SETFONT bypassed override");
    assert.equal(result.explicit, result.inherited, "HTML measurement bypassed override");
  } else {
    assert.ok(result.family.includes("Arial"), "game font was not restored");
  }
}

async function openSettings(page) {
  const panel = page.locator("#settings-panel");
  if (await panel.isHidden()) await page.locator("#open-settings").click();
  await page.locator("#setting-console-font").waitFor();
}

async function waitForFont(page, mode, family) {
  await page.waitForFunction(
    ({ expectedMode, expectedFamily }) => {
      const mode = document.querySelector("#setting-console-font");
      const override = document.documentElement.style.getPropertyValue(
        "--brera-font-override",
      );
      return mode?.value === expectedMode && override.includes(expectedFamily);
    },
    { expectedMode: mode, expectedFamily: family },
  );
}

async function metrics(page) {
  return page.evaluate(() => {
    const element = document.querySelector("#console");
    if (!element) throw new Error("console element is missing");
    const style = getComputedStyle(element);
    return {
      fontSize: style.fontSize,
      lineHeight: style.lineHeight,
      width: style.width,
      height: style.height,
      emueraFontSize: style.getPropertyValue("--emuera-font-size"),
      emueraLineHeight: style.getPropertyValue("--emuera-line-height"),
    };
  });
}

async function storedFont(page) {
  await page.evaluate(() => navigator.locks.request("brera-settings:console-font", () => {}));
  return page.evaluate(async () => new Promise((resolve, reject) => {
    const request = indexedDB.open("brera-settings");
    request.onerror = () => reject(request.error);
    request.onsuccess = () => {
      const database = request.result;
      const transaction = database.transaction("settings", "readonly");
      const read = transaction.objectStore("settings").get("console-font");
      read.onerror = () => reject(read.error);
      read.onsuccess = () => {
        const value = read.result;
        resolve(value && {
          mode: value.mode,
          force: value.force === true,
          name: value.name,
          fileName: value.file?.name ?? null,
          fileBytes: value.file?.data?.byteLength ?? 0,
        });
        database.close();
      };
    };
  }));
}

try {
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await openSettings(page);
  await checkRendering(page);

  assert.equal(await page.locator("#setting-console-font").inputValue(), "game");
  assert.equal(await page.locator("#setting-console-font-force").isChecked(), false);
  assert.equal(await page.locator("#setting-console-font-force").isDisabled(), true);
  const defaultMetrics = await metrics(page);
  assert.equal(
    await page.evaluate(() => document.documentElement.style.getPropertyValue("--brera-font-override")),
    "",
  );

  await page.locator("#setting-console-font").selectOption("builtin");
  await waitForFont(page, "builtin", "Brera Era Mono");
  const builtinMetrics = await metrics(page);
  assert.deepEqual(builtinMetrics, defaultMetrics, "font override changed console geometry");
  await checkRendering(page);
  await page.evaluate(() => {
    const element = document.createElement("section");
    element.id = "font-live-test";
    element.className = "console emuera-sized";
    document.body.append(element);
    new FontTest.ConsoleRenderer(element).render([{id:1,text:"icon",alignment:"LEFT",single:false,noBreak:false,transient:false,segments:[{text:"icon",font:"Arial"}]}]);
  });
  const liveFont = () => page.locator("#font-live-test span").evaluate(span => getComputedStyle(span).fontFamily);
  assert.match(await liveFont(), /Arial/);
  await page.locator("#setting-console-font-force").check();
  await page.waitForFunction(() => document.documentElement.style.getPropertyValue("--brera-font-force").includes("Brera Era Mono"));
  assert.doesNotMatch(await liveFont(), /Arial/);
  await checkRendering(page, "Brera Era Mono");
  await page.locator("#setting-console-font-force").uncheck();
  await page.waitForFunction(() => !document.documentElement.style.getPropertyValue("--brera-font-force"));
  assert.match(await liveFont(), /Arial/);
  await page.locator("#setting-console-font-force").check();
  await page.waitForFunction(() => document.documentElement.style.getPropertyValue("--brera-font-force").includes("Brera Era Mono"));
  assert.equal((await storedFont(page)).force, true);
  await page.reload();
  await openSettings(page);
  await waitForFont(page, "builtin", "Brera Era Mono");
  assert.equal(await page.locator("#setting-console-font-force").isChecked(), true);
  await checkRendering(page, "Brera Era Mono");
  await page.locator("#setting-console-font-force").uncheck();
  await page.waitForFunction(() => !document.documentElement.style.getPropertyValue("--brera-font-force"));
  await checkRendering(page);

  await page.locator("#setting-console-font").selectOption("system");
  await page.locator("#setting-console-font-name").fill("serif");
  const beforeEnter = await page.evaluate(() => ({
    url: location.href,
    timeOrigin: performance.timeOrigin,
  }));
  await page.locator("#setting-console-font-name").press("Enter");
  await waitForFont(page, "system", "serif");
  assert.deepEqual(
    await page.evaluate(() => ({ url: location.href, timeOrigin: performance.timeOrigin })),
    beforeEnter,
    "font name Enter submitted or reloaded the page",
  );
  assert.deepEqual(await metrics(page), defaultMetrics);
  await checkRendering(page);

  await page.locator("#setting-console-font-name").fill('font-family:bad");--font-injected:red;/*');
  await page.locator("#setting-console-font-name").press("Enter");
  await page.waitForFunction(() => {
    const value = document.documentElement.style.getPropertyValue("--brera-font-override");
    return value.includes("font-family:bad") &&
      document.documentElement.style.getPropertyValue("--font-injected") === "";
  });
  assert.equal(
    await page.evaluate(() => document.documentElement.style.getPropertyValue("color")),
    "",
    "system font name injected a CSS declaration",
  );

  assert.deepEqual(await storedFont(page), {
    force: false,
    mode: "system",
    name: 'font-family:bad");--font-injected:red;/*',
    fileName: null,
    fileBytes: 0,
  });
  await page.reload();
  await openSettings(page);
  await page.waitForFunction(
    () => document.querySelector("#setting-console-font")?.value === "system" &&
      document.querySelector("#setting-console-font-name")?.value.includes("font-family:bad"),
  );
  assert.equal(await page.locator("#setting-console-font-name").inputValue(), 'font-family:bad");--font-injected:red;/*');

  await page.locator("#setting-console-font").selectOption("file");
  await page.locator("#setting-console-font-file").setInputFiles({
    name: "brera-era-mono.woff2",
    mimeType: "font/woff2",
    buffer: fontBuffer,
  });
  await page.waitForFunction(() => {
    const mode = document.querySelector("#setting-console-font")?.value;
    const clear = document.querySelector("#clear-console-font-file");
    return mode === "file" && !clear?.hasAttribute("hidden") &&
      document.fonts.check('18px "Brera User Font"');
  });
  const fileMetrics = await metrics(page);
  assert.deepEqual(fileMetrics, defaultMetrics, "uploaded font changed console geometry");
  await checkRendering(page);
  assert.deepEqual(await storedFont(page), {
    force: false,
    mode: "file",
    name: 'font-family:bad");--font-injected:red;/*',
    fileName: "brera-era-mono.woff2",
    fileBytes: fontBuffer.byteLength,
  });

  await page.reload();
  await openSettings(page);
  await waitForFont(page, "file", "Brera User Font");
  await page.waitForFunction(
    () => document.querySelector("#setting-console-font")?.value === "file" &&
      !document.querySelector("#clear-console-font-file")?.hasAttribute("hidden") &&
      document.fonts.check('18px "Brera User Font"'),
  );
  assert.deepEqual(await metrics(page), defaultMetrics);

  await page.locator("#setting-console-font").selectOption("builtin");
  await waitForFont(page, "builtin", "Brera Era Mono");
  assert.equal(await page.evaluate(() => [...document.fonts].some(font => font.family === "Brera User Font")), false);
  assert.equal(await page.locator("#clear-console-font-file").isVisible(), true);
  assert.equal((await storedFont(page)).mode, "builtin");
  const other = await context.newPage();
  await other.goto(new URL("../brera.html", import.meta.url).href);
  await openSettings(other);
  await waitForFont(other, "builtin", "Brera Era Mono");
  await page.locator("#clear-console-font-file").click();
  await page.waitForFunction(() => document.querySelector("#clear-console-font-file")?.hasAttribute("hidden"));
  await other.locator("#setting-console-font-force").check();
  const merged = await storedFont(other);
  assert.equal(merged.fileName, null, "another tab restored the cleared font");
  assert.equal(merged.force, true);
  await other.close();

  await page.locator("#setting-console-font-file").setInputFiles({
    name: "brera-era-mono.woff2",
    mimeType: "font/woff2",
    buffer: fontBuffer,
  });
  await waitForFont(page, "file", "Brera User Font");
  await page.locator("#setting-console-font").selectOption("file");
  await waitForFont(page, "file", "Brera User Font");
  await checkRendering(page);

  await page.locator("#clear-console-font-file").click();
  await page.waitForFunction(
    () => document.querySelector("#setting-console-font")?.value === "game" &&
      document.querySelector("#clear-console-font-file")?.hasAttribute("hidden") &&
      document.documentElement.style.getPropertyValue("--brera-font-override") === "",
  );
  await checkRendering(page);

  await page.locator("#setting-console-font").selectOption("builtin");
  await waitForFont(page, "builtin", "Brera Era Mono");
  await page.context().setOffline(true);
  await page.locator("#setting-console-font-file").setInputFiles({
    name: "too-large.woff2",
    mimeType: "font/woff2",
    buffer: Buffer.alloc(16 * 1024 * 1024 + 1),
  });
  await page.waitForFunction(
    () => document.querySelector("#console-font-status")?.textContent?.includes("16 MiB") &&
      document.querySelector("#setting-console-font")?.value === "builtin" &&
      document.documentElement.style.getPropertyValue("--brera-font-override").includes("Brera Era Mono"),
  );
  assert.deepEqual(await metrics(page), defaultMetrics, "invalid upload changed console geometry");
  await page.locator("#console-font-status").evaluate(element => { element.textContent = ""; });
  await page.locator("#setting-console-font-file").setInputFiles({name:"broken.woff2",mimeType:"font/woff2",buffer:Buffer.from([0,1,2,3])});
  await page.waitForFunction(() => document.querySelector("#console-font-status")?.textContent.includes("Font file could not be loaded"));
  await waitForFont(page, "builtin", "Brera Era Mono");
  await page.setViewportSize({width:360,height:640});
  await page.locator("#setting-console-font").selectOption("system");
  await page.locator("#setting-console-font-name").fill("Noto Sans Mono CJK KR");
  await page.locator("#setting-console-font-name").press("Enter");
  await waitForFont(page,"system","Noto Sans Mono CJK KR");
  await page.locator(".settings-font").scrollIntoViewIfNeeded();
  assert.ok(await page.locator(".settings-font").evaluate(element=>element.scrollWidth<=element.clientWidth+1));
  await page.screenshot({path:"build/console-font-narrow.png"});
  await page.setViewportSize({width:1280,height:900});
  await page.locator(".settings-font").scrollIntoViewIfNeeded();
  await page.screenshot({path:"build/console-font-settings.png"});
  await page.context().setOffline(false);

  const nativeWrites = [];
  let resolveFontRead;
  let fontReadStarted = false;
  let nativeFontValue;
  const pendingFont = new Promise(resolve => {
    resolveFontRead = value => { nativeFontValue = value; resolve(value); };
  });
  const retryPage = await browser.newPage();
  await retryPage.exposeFunction("pendingFontRead", key => {
    if (key !== "console-font") return "";
    fontReadStarted = true;
    return nativeFontValue ?? pendingFont;
  });
  await retryPage.exposeFunction("captureFontWrite", (key, value) => { nativeWrites.push([key, value]); });
  await retryPage.exposeFunction("compareFontWrite", (key, expected, value) => {
    if ((key === "console-font" ? nativeFontValue ?? "" : "") !== expected) return false;
    if (key === "console-font") nativeFontValue = value;
    nativeWrites.push([key, value]);
    return true;
  });
  await retryPage.addInitScript(() => {
    globalThis.__BRERA_DESKTOP_NONCE__ = "font-retry-test";
    globalThis.breraDesktopBeginSettingsWriter = async () => 1;
    globalThis.breraDesktopReadSettings = key => globalThis.pendingFontRead(key);
    globalThis.breraDesktopWriteSettings = (key, value) => globalThis.captureFontWrite(key, value);
    globalThis.breraDesktopCompareSettings = async (key, expected, value) => {
      const saved = await globalThis.compareFontWrite(key, expected, value);
      if (saved && key === "console-font") globalThis.fontSaved = true;
      return saved;
    };
  });
  await retryPage.goto(new URL("../brera.html", import.meta.url).href);
  await retryPage.locator("#open-settings").click();
  await retryPage.locator("#setting-console-font").selectOption("builtin");
  for (let attempt = 0; !fontReadStarted && attempt < 100; attempt += 1) {
    await new Promise(resolve => setTimeout(resolve, 10));
  }
  assert.ok(fontReadStarted, "font restore did not start");
  resolveFontRead(JSON.stringify({
    mode: "file",
    name: "",
    file: {
      name: "saved.woff2",
      data: { __breraArrayBuffer: fontBuffer.toString("base64") },
    },
  }));
  await retryPage.waitForFunction(() => document.querySelector("#setting-console-font")?.value === "builtin");
  await retryPage.waitForFunction(() => globalThis.fontSaved);
  const savedFont = JSON.parse(nativeWrites.find(([key]) => key === "console-font")?.[1] ?? "null");
  assert.equal(savedFont.mode, "builtin");
  assert.equal(savedFont.file?.name, "saved.woff2", "pending restore must preserve the saved font file");
  assert.equal(typeof savedFont.file?.data?.__breraArrayBuffer, "string");
  await retryPage.close();
} finally {
  await browser.close();
}

console.log("console font browser ok");
