import assert from "node:assert/strict";
import { launchChromium } from "./lib/browser.mjs";

const browser = await launchChromium();
try {
  for (const mode of ["success", "failure", "escape", "timeout"]) {
    const page = await browser.newPage({ viewport: { width: 1200, height: 900 } });
    await page.goto(process.env.BRERA_TEST_PAGE ?? new URL("../brera.html", import.meta.url).href);
    await page.evaluate(async (mode) => {
      const canvas = new OffscreenCanvas(2, 2);
      const context = canvas.getContext("2d");
      context.fillStyle = "#112233";
      context.fillRect(0, 0, 1, 2);
      context.fillStyle = "#aabbcc";
      context.fillRect(1, 0, 1, 2);
      const bytes = await canvas.convertToBlob({ type: "image/png" });
      let release;
      const gate = new Promise((resolve) => { release = resolve; });
      globalThis.releaseMap = release;
      globalThis.mapBlocked = false;
      globalThis.mapArmed = false;
      globalThis.mapReads = 0;
      const image = "<button value='9'><img src='normal' srcm='map' width='40px' height='40px'></button>";
      const fillers = Array.from({ length: 4 }, (_, index) => `<img src='fill${index}' width='1px' height='1px'>`).join("");
      const prefix = mode === "failure" ? `HTML_PRINT "<img src='map' width='1px' height='1px'>"\nINPUT\nHTML_PRINT "${fillers}${image}"\n` : `HTML_PRINT "${image}"\n`;
      const source = `@SYSTEM_TITLE\n${prefix}TINPUT 3000,7,0,"expired",1\nPRINTFORML VALUE={RESULT} COLOR={RESULT:3}\nRETURN\n`;
      if (mode !== "failure") {
        const NativeDecompressionStream = globalThis.DecompressionStream;
        globalThis.DecompressionStream = class {
          constructor(format) {
            const stream = new NativeDecompressionStream(format);
            this.writable = stream.writable;
            this.readable = stream.readable.pipeThrough(new TransformStream({
              async transform(chunk, controller) {
                if (globalThis.mapArmed && !globalThis.mapBlocked) {
                  globalThis.mapBlocked = true;
                  await gate;
                }
                controller.enqueue(chunk);
              },
            }));
          }
        };
      }
      const file = (name, data, map = false) => ({
        kind: "file", name,
        async getFile() {
          if (map) {
            globalThis.mapReads += 1;
            if (globalThis.mapArmed) {
              globalThis.mapBlocked = true;
              await gate;
              if (mode === "failure") throw new Error("map read failed");
            }
          }
          return new File([data], name, { lastModified: 1 });
        },
      });
      const dir = (name, files) => ({
        kind: "directory", name,
        async getFileHandle(key) { const value = files.get(key); if (value?.kind === "file") return value; throw new DOMException("missing", "NotFoundError"); },
        async getDirectoryHandle(key) { const value = files.get(key); if (value?.kind === "directory") return value; throw new DOMException("missing", "NotFoundError"); },
        async *entries() { yield* files; },
      });
      const resourceFiles = new Map([
        ["normal.png", file("normal.png", bytes)],
        ["map.png", file("map.png", bytes, true)],
      ]);
      let declarations = "normal,normal.png\nmap,map.png\n";
      if (mode === "failure") {
        const padded = new Uint8Array(16 * 1024 * 1024);
        padded.set(new Uint8Array(await bytes.arrayBuffer()));
        for (let index = 0; index < 4; index += 1) {
          const name = `fill${index}`;
          declarations += `${name},${name}.png\n`;
          resourceFiles.set(`${name}.png`, file(`${name}.png`, padded));
        }
      }
      resourceFiles.set("images.csv", file("images.csv", declarations));
      const resources = dir("resources", resourceFiles);
      const root = dir("fixture", new Map([
        ["TEST.ERB", file("TEST.ERB", source)],
        ["emuera.config", file("emuera.config", "UseMouse:YES\n")],
        ["resources", resources],
      ]));
      window.showDirectoryPicker = async () => root;
    }, mode);
    await page.locator("#select-folder").click();
    await page.locator("#start-project").click();
    await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputKind === "integer");
    await page.locator(".console-image img").first().waitFor({ state: "visible" });
    await page.waitForFunction(() => globalThis.mapReads >= 2);
    if (mode === "failure") {
      await page.waitForFunction(() => document.querySelector(".console-image img")?.naturalWidth > 0);
      await page.locator("#command-input").fill("1");
      await page.locator("#input-line").evaluate((form) => form.requestSubmit());
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.inputGeneration === "2");
      await page.waitForFunction(() => {
        const images = [...document.querySelectorAll(".console-image img")];
        return images.length >= 6 && images.every((image) => image.complete && image.naturalWidth > 0);
      }, null, { timeout: 30000 });
    }
    await page.waitForTimeout(250);
    await page.evaluate((mode) => {
      globalThis.mapArmed = true;
      if (mode === "timeout") {
        const original = window.setTimeout;
        window.setTimeout = (callback, delay, ...args) => original(callback, delay === 30_000 ? 100 : delay, ...args);
        globalThis.restoreMapTimeout = () => { window.setTimeout = original; };
      }
    }, mode);
    const box = await page.locator("button.console-choice .console-image img").last().boundingBox();
    await page.mouse.click(box.x + box.width * 0.75, box.y + box.height * 0.5);
    await page.waitForFunction(() => globalThis.mapBlocked);
    if (mode === "escape") {
      await page.keyboard.press("Escape");
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Image map input cancelled"));
    } else if (mode === "timeout") {
      await page.waitForFunction(() => document.querySelector("#status")?.dataset.notice?.includes("Image map input timed out"));
      await page.evaluate(() => globalThis.restoreMapTimeout());
    } else {
      await page.waitForTimeout(3200);
    }
    await page.evaluate(() => globalThis.releaseMap());
    await page.waitForFunction(() => document.querySelector("#status")?.textContent === "Stopped");
    const output = await page.locator("#console").innerText();
    assert.match(output, mode === "success" ? /VALUE=9 COLOR=11189196/ : /VALUE=7/);
    await page.close();
  }
} finally {
  await browser.close();
}
console.log("timed image map browser ok");
