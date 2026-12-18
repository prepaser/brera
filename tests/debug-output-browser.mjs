import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";

import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const bundle = "build/runtime/debug-output-browser.js";
await build({
  entryPoints: ["web/runtime/debug-output.ts"],
  bundle: true,
  format: "iife",
  globalName: "BreraDebugTest",
  platform: "browser",
  outfile: bundle,
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.setContent("<section id='panel' hidden><pre id='output'></pre></section>");
  await page.addScriptTag({ path: bundle });
  const state = await page.evaluate(() => {
    const panel = document.querySelector("#panel");
    const output = document.querySelector("#output");
    const debug = new BreraDebugTest.DebugOutput(panel, output);
    const normal = debug.apply([
      { op: "debugText", text: "alpha" },
      { op: "debugNewline" },
      { op: "text", text: "game" },
      { op: "debugClear" },
      { op: "debugText", text: "omega" },
    ]);
    const rendered = {
      hidden: panel.hidden,
      text: output.textContent,
      normal,
    };
    debug.reset();
    const reset = { hidden: panel.hidden, text: output.textContent };
    debug.apply([
      { op: "debugText", text: `old${"x".repeat(BreraDebugTest.MAX_DEBUG_OUTPUT_LENGTH)}` },
      { op: "debugText", text: "tail" },
    ]);
    return {
      rendered,
      reset,
      bounded: {
        length: output.textContent.length,
        start: output.textContent.slice(0, 4),
        end: output.textContent.slice(-4),
      },
    };
  });
  assert.deepEqual(state, {
    rendered: {
      hidden: false,
      text: "omega",
      normal: [{ op: "text", text: "game" }],
    },
    reset: { hidden: true, text: "" },
    bounded: {
      length: 1_000_000,
      start: "xxxx",
      end: "tail",
    },
  });
} finally {
  await browser.close();
}

console.log("debug output browser ok");
