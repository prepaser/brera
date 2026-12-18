import assert from "node:assert/strict";
import { mkdir } from "node:fs/promises";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
const script = "build/runtime/runtime-timers-test.js";
await build({
  stdin: {
    contents:
      'export { createRuntimeController, runtimeState } from "./web/runtime/controller.ts";',
    resolveDir: process.cwd(),
    sourcefile: "runtime-timers-entry.ts",
  },
  outfile: script,
  bundle: true,
  format: "iife",
  globalName: "BreraTimerTest",
  platform: "browser",
  target: "chrome120",
  define: { __BRERA_CORE_HASH__: '"runtime-timers-test"' },
});

const browser = await launchChromium();
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ path: script });
  const result = await page.evaluate(async () => {
    const nativeSetTimeout = globalThis.setTimeout;
    const delays = [];
    globalThis.setTimeout = (callback, delay, ...arguments_) => {
      if (Number(delay) > 1_000_000_000) delays.push(Number(delay));
      return nativeSetTimeout(callback, delay, ...arguments_);
    };
    try {
      const timed = BreraTimerTest.createRuntimeController();
      await timed.load({
        profile: "emuEe",
        sources: [{
          path: "ERB/TWAIT.ERB",
          layer: 0,
          text: "@SYSTEM_TITLE\nTWAIT 2147483648, 1\nRETURN\n",
        }],
      });
      await timed.start();
      const timedState = BreraTimerTest.runtimeState(timed);
      timed.dispose();

      const waiting = BreraTimerTest.createRuntimeController();
      await waiting.load({
        profile: "emuEe",
        sources: [{
          path: "ERB/ASYNCWAIT.ERB",
          layer: 0,
          text: [
            "@SYSTEM_TITLE",
            'LOCAL = ASYNC("SPIN")',
            "PRINTVL ASYNCWAIT(LOCAL, 2147483648)",
            "RETURN",
            "@SPIN()",
            "#FUNCTION",
            "WHILE 1",
            "WEND",
            "RETURNF 0",
          ].join("\n"),
        }],
      });
      await waiting.start();
      const started = performance.now();
      while (delays.length < 2 && performance.now() - started < 5_000) {
        await new Promise((resolve) => nativeSetTimeout(resolve, 0));
      }
      const waitingState = BreraTimerTest.runtimeState(waiting);
      await waiting.stop();
      waiting.dispose();
      return { delays, timedState, waitingState };
    } finally {
      globalThis.setTimeout = nativeSetTimeout;
    }
  });
  assert.deepEqual(result.delays, [0x7fff_ffff, 0x7fff_ffff]);
  assert.equal(result.timedState, "waitingInput");
  assert.equal(result.waitingState, "waitingHost");
} finally {
  await browser.close();
}

console.log("runtime timers ok");
