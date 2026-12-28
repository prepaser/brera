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

const mixed = `#DIM DATA_POINTS, 3
#DIM I
#DIM ACC
#DIMS NOTE
@SYSTEM_TITLE
DATA_POINTS:0 = 1
DATA_POINTS:1 = 2
DATA_POINTS:2 = 3
FOR I, 0, 950
    IF I < 400
        ACC += DATA_POINTS:(I % 3)
    ELSE
        ACC += ADJUST(I)
    ENDIF
NEXT
PRINTVL ARG@ADJUST
PRINTVL ACC
FOR I, 0, 650
    ACC += MIXED_STEP(I)
NEXT
PRINTVL ACC
PRINTVL ARG@DOUBLE_INT
PRINTSL NOTE
INPUT
RETURN
@ADJUST(ARG)
#FUNCTION
RETURNF LIMIT(MAX(ABS(500 - ARG), SIGN(ARG)), 1, 250) + GETBIT(ARG, 2)
@MIXED_STEP(ARG)
#FUNCTION
LOCAL = DOUBLE_INT(ARG)
NOTE = {LOCAL}
LOCAL:1 = DOUBLE_INT(LOCAL)
RETURNF LOCAL:1
@DOUBLE_INT(ARG)
#FUNCTION
RETURNF MIN(ARG * 2, 5000)
`;

const branches = `#DIM I
#DIM TOTAL
#DIM WHO
#DIM CHARADATA POINTS, 6
@SYSTEM_TITLE
ADDVOIDCHARA
POINTS:0:3 = 7
FOR I, 0, 2000
    SIF I == 1300
        BREAK
    SIF I % 4 == 0
        CONTINUE
    TOTAL += POINTS:WHO:3
NEXT
PRINTVL I
PRINTVL TOTAL
INPUT
RETURN
`;

const strings = `#DIM I
#DIM TOTAL
#DIMS WORD
@SYSTEM_TITLE
FOR I, 0, 800
    WORD '= PICK_TEXT("한글", I)
    TOTAL += CHECK_TEXT(WORD)
NEXT
PRINTSL WORD
PRINTSL ARGS@PICK_TEXT
PRINTVL TOTAL
INPUT
RETURN
@PICK_TEXT(ARGS,ARG)
#FUNCTIONS
IF ARG < 200 || (ARG >= 500 && ARG < 600)
    RETURNF "a" + ARGS
ENDIF
RETURNF ARGS
@CHECK_TEXT(ARGS)
#FUNCTION
SIF ARGS == "한글"
    RETURNF STRLENSU(ARGS)
RETURNF STRLENS(ARGS)
`;

const selection = `#DIM I
#DIM TOTAL
@SYSTEM_TITLE
FOR I, 0, 850
    TOTAL += SELECT_NUM(I % 3)
    TOTAL += SELECT_TEXT("A")
NEXT
PRINTVL TOTAL
INPUT
RETURN
@SELECT_NUM(ARG)
#FUNCTION
SELECTCASE ARG
    CASE 0
        RETURNF 5
    CASE 1
        RETURNF 6
    CASEELSE
        RETURNF 7
ENDSELECT
@SELECT_TEXT(ARGS)
#FUNCTION
SELECTCASE ARGS
    CASE "A"
        RETURNF 2
    CASE "B"
        RETURNF 3
    CASEELSE
        RETURNF 4
ENDSELECT
`;

const long = { text: source(300_000), stepBudget: 50_000, timed: true, counters: ["iterations"] };
const cases = [
  { text: source(1800), stepBudget: 53, counters: ["calls", "direct", "inlined", "iterations"] },
  { text: source(1800), stepBudget: 100_000, counters: ["iterations"] },
  { text: mixed, stepBudget: 61, counters: ["inlined", "iterations", "blocks"] },
  { text: branches, stepBudget: 53, counters: ["iterations"] },
  { text: strings, stepBudget: 79, counters: ["calls"] },
  { text: selection, stepBudget: 73, counters: ["calls"] },
  long, long, long,
];

async function run(browser, file, enabled) {
  const page = await browser.newPage();
  const reports = [];
  page.on("console", message => {
    if (message.text().startsWith("BRERA_JIT ")) reports.push(message.text());
  });
  try {
    await page.goto(pathToFileURL(resolve(file)).href);
    await page.addScriptTag({ content: outputFiles[0].text });
    const result = await page.evaluate(async ({ cases, enabled }) => {
      const results = [];
      const samples = [];
      for (const { text, stepBudget, timed } of cases) {
        const events = [];
        const ready = Promise.withResolvers();
        const runtime = jitBench.createRuntimeController({
          stepBudget,
          ...(enabled ? { jitEnabled: () => true } : {}),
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
    }, { cases, enabled });
    return { ...result, reports };
  } finally {
    await page.close();
  }
}

const browser = await launchChromium();
try {
  const file = process.argv[2] ?? "brera.html";
  const baseline = await run(browser, file, false);
  const jit = await run(browser, file, true);
  assert.deepEqual(baseline.reports, []);
  assert.deepEqual(jit.results, baseline.results);
  assert.equal(jit.reports.length, jit.results.length, jit.reports.join("\n"));
  for (const [index, report] of jit.reports.entries()) {
    assert.match(report, /failures=0/);
    for (const counter of cases[index].counters) {
      assert.match(report, new RegExp(`\\b${counter}=[1-9]`));
    }
  }
  console.log("Matching outputs, yields and replay digests");
  for (const [name, { samples }] of Object.entries({ baseline, jit })) {
    const median = samples.toSorted((a, b) => a - b)[1];
    console.log(name, "300k loop median", median.toFixed(1), "ms", samples.map(Math.round));
  }
} finally {
  await browser.close();
}
