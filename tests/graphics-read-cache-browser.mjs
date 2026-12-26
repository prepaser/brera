import assert from "node:assert/strict";
import { build } from "esbuild";
import { launchChromium } from "./lib/browser.mjs";

const { outputFiles: [{ text: bundle }] } = await build({
  stdin: {
    contents: `export { ProjectHost } from "./web/runtime/project.ts"; export { RuntimeSession } from "./web/runtime/controller.ts"; export { ReplayTrace } from "./web/runtime/replay.ts"; export { encodePacket } from "./web/runtime/protocol.ts";`,
    resolveDir: process.cwd(),
  },
  bundle: true,
  write: false,
  format: "iife",
  globalName: "GraphicsReadTest",
  platform: "browser",
  define: { __BRERA_CORE_HASH__: '"graphics-read-test"' },
});

const browser = await launchChromium({ timeout: 15_000 });
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ content: bundle });
  const results = await page.evaluate(async () => {
    const source = `@SYSTEM_TITLE
#DIM X
#DIM Y
GCREATE 1,64,64
GCLEAR 1,0xff112233
FOR Y,0,64
FOR X,0,64
LOCAL:0 = GGETCOLOR(1,X,Y)
NEXT
NEXT
PRINTVL LOCAL:0
PRINTVL GGETCOLOR(1,CHANGE(),0)
PRINTVL GGETCOLOR(1,0,0)
PRINTVL GGETCOLOR(999,CHANGE(),0)
PRINTVL FLAG:0
FOR X,0,4
LOCAL:1 = GGETCOLOR(1,X,1)
GSETCOLOR 1,X,1,-12298906
NEXT
PRINTVL GGETCOLOR(1,3,1)
PRINTVL GGETCOLOR(1,32,0)
PRINTVL GGETCOLOR(1,0,32)
GCREATE 2,64,64
GCLEAR 2,0xff445566
PRINTVL GGETCOLOR(2,0,0)
GSETCOLOR 1,0,0,-12298906
PRINTVL GGETCOLOR(2,0,0)
RETURN
@CHANGE()
#FUNCTION
FLAG:0 += 1
GSETCOLOR 1,0,0,-12298906
RETURNF 0
`;
    async function run(cached, stepBudget) {
      const provider = { kind: "http", identity: "graphics-read-test", writable: false,
        capabilities: { list: true, read: true, write: false, delete: false },
        async list() { return []; }, async readFile() { return null; } };
      const host = new GraphicsReadTest.ProjectHost(provider, () => true);
      const exchanges = [];
      const output = [];
      const trace = new GraphicsReadTest.ReplayTrace();
      const calls = {};
      let finish;
      const done = new Promise((resolve) => { finish = resolve; });
      const capabilities = {
        graphics: (command, ...args) => {
          calls[command] = (calls[command] ?? 0) + 1;
          return host.graphics(command, ...args);
        },
      };
      if (cached) capabilities.graphicsReadPixels = (id, x, y, size) => {
        calls.readPixels = (calls.readPixels ?? 0) + 1;
        (calls.tileSizes ??= []).push(size);
        const tile = host.graphicsReadPixels(id, x, y, size);
        (calls.tileBytes ??= []).push(tile?.data.byteLength ?? 0);
        return tile;
      };
      const runtime = new GraphicsReadTest.RuntimeSession({ host: capabilities, ...(stepBudget ? { stepBudget } : {}),
        onEvent(event) {
          if (event.type === "outputBatch") { output.push(...event.ops); trace.output(event.ops); }
          if (event.type === "halt" || event.type === "fault") finish(event);
        },
      }, { cacheGraphicsHost: () => true, hostExchange: (request, response) => exchanges.push([request, response]) });
      try {
        await runtime.load({ profile: "emuEe", sources: [{ path: "ERB/MAIN.ERB", text: stepBudget === 1 ? source.replaceAll("64", "4") : source, layer: 0 }] });
        await runtime.start();
        const event = await Promise.race([done, new Promise((_, reject) => setTimeout(() => reject(new Error("timeout")), 30_000))]);
        const digest = async (value) => Array.from(new Uint8Array(await crypto.subtle.digest("SHA-256", GraphicsReadTest.encodePacket(value))));
        return { event: event.type, output: await digest(output), trace: trace.outputDigest(), exchanges: await digest(exchanges), calls, count: exchanges.length };
      } finally {
        await runtime.dispose();
        host.dispose();
      }
    }
    return [await run(false), await run(true), await run(true, 1)];
  });
  assert.equal(results[0].event, "halt");
  assert.equal(results[1].event, "halt");
  assert.deepEqual(results[1].output, results[0].output);
  assert.equal(results[1].trace, results[0].trace);
  assert.deepEqual(results[1].exchanges, results[0].exchanges);
  assert.equal(results[1].count, results[0].count);
  assert.ok(results[1].calls.getColor < results[0].calls.getColor / 10, JSON.stringify(results));
  assert.equal(results[1].calls.tileSizes[0], 256);
  assert.deepEqual(results[1].calls.tileSizes.slice(-5), [32, 32, 256, 32, 32]);
  assert.deepEqual(results[1].calls.tileBytes.slice(-5), [4096, 4096, 16384, 4096, 4096]);
  assert.equal(results[2].event, "halt");
  assert.equal(results[2].calls.readPixels, undefined);
  console.log("graphics read cache browser: ok", results.map(({ calls, count }) => ({ calls, count })));
} finally {
  await browser.close();
}
