import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  entryPoints: ["web/runtime/console-viewport.ts"],
  bundle: true,
  format: "iife",
  globalName: "BreraViewportTest",
  platform: "browser",
  write: false,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent(
    '<!doctype html><div id="console" style="box-sizing:border-box;font:32px sans-serif;padding:0;width:33px;height:100px"></div>',
  );
  await page.addScriptTag({ content: bundle });
  const result = await page.evaluate(() => {
    const element = document.querySelector("#console");
    let expandRule;
    const viewport = BreraViewportTest.observeConsoleViewport(
      element,
      (_columns, _size, expand) => {
        expandRule = expand;
      },
    );
    const family = "👨‍👩‍👧‍👦";
    const narrow = expandRule(family);
    element.style.width = "72px";
    viewport.sync();
    const wider = expandRule(family);
    const long = expandRule("x".repeat(100_000));
    viewport.dispose();
    return { family, narrow, wider, longLength: long.length };
  });
  assert.equal(result.narrow, "");
  assert.equal(result.wider, result.family);
  assert.ok(result.longLength < 100_000);
} finally {
  await browser.close();
}

console.log("console viewport browser ok");
