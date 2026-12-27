import assert from "node:assert/strict";
import { resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { build } from "esbuild";
import { launchChromium } from "../tests/lib/browser.mjs";

const { outputFiles } = await build({
  stdin: {
    contents: 'export { createRuntimeController, snapshotRuntime } from "./web/runtime/controller.ts"; export { runtimeReplayDigest } from "./web/runtime/replay.ts";',
    resolveDir: process.cwd(),
  },
  bundle: true,
  write: false,
  globalName: "jitBench",
  define: { __BRERA_CORE_HASH__: '"jit-test"' },
});

const source = iterations => `#DIM ACC, 3
#DIM TEMP_ARRAY, 2
#DIM N
#DIM I
#DIM CHARADATA TEST_VALUE, 24
#DIMS LOOKUP, 24
@SYSTEM_TITLE
ADDVOIDCHARA
LOOKUP:3 = ok
TEST_VALUE:0:3 = 8
ACC:1 = 123
ACC:2 = 9
FOR N, 0, ${iterations}
    ACC:1 = ACC:1 * 1000003 + N
    ACC:2 += (ACC:1 >> 9) ^ N
NEXT
FOR I, 1000, 0, -2
    ACC:1 += I
    ACC:2 = ACC:2 ^ (ACC:1 << I)
NEXT
PRINTVL ACC:1
PRINTVL ACC:2
PRINTVL N
PRINTVL I
FOR I, 0, 850
    ACC:0 += SCORE(I)
    ACC:0 += CHECK(0, I % 5)
NEXT
PRINTVL ACC:0
PRINTVL LOCAL@CHECK
PRINTVL ARG@SCORE
PRINTVL ARG@SCALE_INT
PRINTVL ARG@TWICE
FOR I, 0, 800
    TEMP_ARRAY:1 = I >= 128
    TEMP_ARRAY:1 = 0
NEXT
INPUT
RETURN
@CHECK(OWNER,NUMBER)
#FUNCTION
#DIM OWNER
#DIM NUMBER
LOCAL = NUMBER + 2
SIF LOOKUP:LOCAL == ""
    RETURNF 0
SIF TEST_VALUE:OWNER:LOCAL == 8
    RETURNF 1
RETURNF 2
@SCORE(ARG)
#FUNCTION
RETURNF SCALE_INT(ARG) + 3
@SCALE_INT(ARG)
#FUNCTION
IF INRANGE(ARG, 200, 500)
    RETURNF 7
ELSE
    RETURNF TWICE(ARG)
ENDIF
@TWICE(ARG)
#FUNCTION
RETURNF ARG * 2
`;

async function run(browser, file) {
  const page = await browser.newPage();
  const reports = [];
  page.on("console", message => {
    if (message.text().startsWith("BRERA_JIT ")) reports.push(message.text());
  });
  try {
    await page.goto(pathToFileURL(resolve(file)).href);
    await page.addScriptTag({ content: outputFiles[0].text });
    const result = await page.evaluate(async ({ short, long }) => {
      const results = [];
      const samples = [];
      for (const stepBudget of [53, 100_000, 50_000, 50_000, 50_000]) {
        const timed = stepBudget === 50_000;
        const text = timed ? long : short;
        const events = [];
        const ready = Promise.withResolvers();
        const runtime = jitBench.createRuntimeController({
          stepBudget,
          onEvent(event) {
            if (event.type === "halt") ready.reject(new Error("Unexpected halt before INPUT"));
            if (event.type === "fault") ready.reject(new Error(event.fault.message));
            if (event.type === "needInput") ready.resolve();
            if (event.type === "yield" || event.type === "outputBatch") events.push(event);
          },
        });
        try {
          await runtime.load({ profile: "emuEe", sources: [{ path: "ERB/JIT.ERB", layer: 0, text }] });
          const start = performance.now();
          await runtime.start();
          await ready.promise;
          if (timed) samples.push(performance.now() - start);
          const snapshot = await jitBench.snapshotRuntime(runtime);
          results.push({ events, digest: await jitBench.runtimeReplayDigest(snapshot, false) });
        } finally {
          runtime.dispose();
        }
      }
      return { results, samples };
    }, { short: source(1800), long: source(300_000) });
    return { ...result, reports };
  } finally {
    await page.close();
  }
}

const browser = await launchChromium();
try {
  const baseline = await run(browser, "brera.html");
  const jit = await run(browser, process.argv[2] ?? "build/brera-jit.html");
  assert.deepEqual(baseline.reports, []);
  assert.deepEqual(jit.results, baseline.results);
  assert.equal(jit.reports.length, jit.results.length);
  for (const report of jit.reports) {
    assert.match(report, /calls=[1-9]\d* direct=[1-9]\d* inlined=[1-9]\d* iterations=[1-9]\d* failures=0/);
  }
  console.log("Matching outputs, yields and replay digests");
  for (const [name, { samples }] of Object.entries({ baseline, jit })) {
    const median = samples.toSorted((a, b) => a - b)[1];
    console.log(name, "300k loop median", median.toFixed(1), "ms", samples.map(Math.round));
  }
} finally {
  await browser.close();
}
