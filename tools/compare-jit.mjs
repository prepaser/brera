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
WHO = 2
FOR LOCAL:2, 0, 960
    TOTAL += LOCAL:WHO
NEXT
PRINTVL TOTAL
INPUT
RETURN
`;

const rows = `#DIM CHARADATA POINTS, 2400
#DIMS LABELS, 2400
#DIM TOTAL
@SYSTEM_TITLE
ADDVOIDCHARA
LABELS:1789 = found
POINTS:0:1789 = 7
FOR LOCAL:2, 100, 2100
    IF MATCH_ROW(LOCAL, LOCAL:2, "found")
        TOTAL += LOCAL:2
        BREAK
    ENDIF
NEXT
PRINTVL TOTAL
PRINTVL LOCAL:2
PRINTVL LOCAL@MATCH_ROW
PRINTSL ARGS@HAS_LABEL
INPUT
RETURN
@MATCH_ROW(OWNER,NUMBER,ARGS)
#FUNCTION
#DIM OWNER
#DIM NUMBER
LOCAL = NUMBER
LOCAL = LOCAL + 500
SIF LABELS:LOCAL == ""
    RETURNF 0
SIF POINTS:OWNER:LOCAL == 7
    RETURNF HAS_LABEL(ARGS)
RETURNF 0
@HAS_LABEL(ARGS)
#FUNCTION
RETURNF ARGS == "found"
`;

const extended = `#DIM TOTAL
#DIM I
@SYSTEM_TITLE
FOR I, 0, 500
    TOTAL += MANY_STEPS(I)
NEXT
PRINTVL TOTAL
PRINTVL LOCAL@MANY_STEPS
INPUT
RETURN
@MANY_STEPS(ARG)
#FUNCTION
LOCAL = ARG
${"LOCAL += 1\n".repeat(70)}
RETURNF LOCAL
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

const lazyWrites = `#DIM CELLS, 65536
#DIM I
#DIM TOTAL
@SYSTEM_TITLE
FOR I, 0, 300
    SIF I == 128
        CELLS:0 = 1
    SIF I == 130
        CELLS:0 = 2
NEXT
FOR I, 0, 300
    SIF I >= 128
        TOTAL += WIDTH_OF("abc")
NEXT
FOR I, 0, 300
    TOTAL += GROUPMATCH(I % 4, UNIT(), UNIT(), 0)
NEXT
PRINTVL TOTAL
PRINTVL CELLS:0
INPUT
RETURN
@WIDTH_OF(TEXT_ARG:0)
#FUNCTION
#DIMS TEXT_ARG, 65536
RETURNF STRLENSU(TEXT_ARG:0)
@UNIT()
#FUNCTION
RETURNF 1
`;

const partialLoop = `#DIM I
#DIMS KEYS, 600
#DIM VALUES, 600
@SYSTEM_TITLE
KEYS:300 = ignored
KEYS:450 = found
VALUES:450 = 3
FOR I, 0, 600
    SIF KEYS:I == ""
        CONTINUE
    SIF VALUES:I == 0
        CONTINUE
    PRINTVL I
NEXT
PRINTVL I
INPUT
RETURN
`;

const stringCalls = `#DIM I
#DIMS WORD
@SYSTEM_TITLE
FOR I, 0, 600
    WORD '= WRAP_TEXT("key", I)
NEXT
PRINTSL WORD
PRINTSL ARGS@INNER_TEXT
PRINTVL ARG@INNER_TEXT
INPUT
RETURN
@WRAP_TEXT(ARGS,ARG)
#FUNCTIONS
RETURNF INNER_TEXT(ARGS, ARG)
@INNER_TEXT(ARGS,ARG,ARG:1=7)
#FUNCTIONS
SIF ARG < 200
    RETURNF ARGS
RETURNF TOSTR(ARG + ARG:1)
`;

const selection = `#DIM I
#DIM TOTAL
@SYSTEM_TITLE
FOR I, 0, 850
    TOTAL += SELECT_NUM(I % 3)
    TOTAL += SELECT_TEXT("A")
    TOTAL += SELECT_TEXT("missing")
    TOTAL += SELECT_TEXT("Z")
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
    CASE "B", "Z"
        RETURNF 3
${Array.from({ length: 12 }, (_, i) => `    CASE "K${i}"
        RETURNF ${i}`).join("\n")}
    CASEELSE
        RETURNF 4
ENDSELECT
`;

const commands = `#DIM I
#DIM ACC
#DIM CHANGES
#DIMS KEY
@SYSTEM_TITLE
FOR I, 0, 650
    ACC += DISPATCH_VALUE("GET", I)
NEXT
PRINTVL ACC
FOR I, 0, 1100
    KEY = GET
    SIF I % 5 == 1
        KEY = ALIAS
    SIF I % 7 == 3
        KEY = ADD
    SIF I % 9 == 2
        KEY = UNKNOWN
    ACC += DISPATCH_VALUE(KEY, I)
NEXT
PRINTVL CHANGES
PRINTVL ACC
PRINTSL ARGS@DISPATCH_VALUE
INPUT
RETURN
@DISPATCH_VALUE(ARGS, ARG)
#FUNCTION
SELECTCASE ARGS
    CASE "GET", "ALIAS"
        RETURNF ARG * 3
    CASE "ADD"
        CHANGES++
        RETURNF CHANGES
    CASEELSE
        RETURNF -1
ENDSELECT
`;

const defaults = `#DIM I
#DIM N
#DIM ITEM_VALUES, 128
#DIMS NOTE
@SYSTEM_TITLE
ITEM_VALUES:1 = 7
FOR I, 0, 1100
    N = I % 128
    SIF I >= 400 && I < 480
        N = -1
    NOTE = {READ_ITEM(N)}
    SIF I == 401 || I == 513
        PRINTSL NOTE
NEXT
PRINTSL NOTE
PRINTSL ARGS@READ_ITEM
INPUT
RETURN
@READ_ITEM(ARG, ARGS="GET")
#FUNCTION
SELECTCASE ARGS
    CASE "GET"
        SIF ARG < 0
            RETURNF -1
        RETURNF ITEM_VALUES:ARG + 1
    CASEELSE
        N++
        RETURNF 0
ENDSELECT
`;

const regions = `#DIM I
#DIM ACC
#DIM N
#DIMS LOG_TEXT
@SYSTEM_TITLE
FOR I, 0, 600
    N = I + 3
    IF I % 2
        ACC += N
        N = 7
    ELSE
        ACC -= N
        N = 4
    ENDIF
    ACC += (N + I) * (N + I)
    SIF I % 71 == 0
        PRINTVL ACC
    ACC += PARTIAL(I, N)
NEXT
PRINTVL ACC
PRINTSL LOG_TEXT
INPUT
RETURN
@PARTIAL(ARG, ARG:1)
#FUNCTION
LOG_TEXT = {ARG}
RETURNF SCALE(ARG * 2 + ARG:1) + (ARG + ARG:1) * (ARG + ARG:1)
@SCALE(ARG)
#FUNCTION
ARG += 4
RETURNF ARG / 2
`;

const dense = `#DIM I
#DIM N
#DIM TOTAL
#DIM VALUES, 2048
@SYSTEM_TITLE
VALUES:3 = 1
VALUES:1500 = 7
FOR N, 0, 250
    FOR I, 2047, -1, -1
        TOTAL += VALUES:I
        SIF VALUES:I && N % 2
            BREAK
    NEXT
NEXT
PRINTVL TOTAL
PRINTVL I
INPUT
RETURN
`;

const long = { text: source(300_000), stepBudget: 50_000, timed: true, counters: ["iterations", "loop_pairs_total"] };
const cases = [
  { text: source(1800), stepBudget: 53, counters: ["calls", "direct", "inlined", "iterations"] },
  { text: source(1800), stepBudget: 100_000, counters: ["iterations"] },
  { text: mixed, stepBudget: 61, counters: ["inlined", "iterations", "blocks"] },
  { text: branches, stepBudget: 53, counters: ["iterations"] },
  { text: rows, stepBudget: 20_000, counters: ["iterations", "direct", "inlined"] },
  { text: extended, stepBudget: 571, counters: ["iterations", "direct"] },
  { text: strings, stepBudget: 79, counters: ["calls"] },
  { text: selection, stepBudget: 73, counters: ["calls"] },
  { text: lazyWrites, stepBudget: 100_000, counters: ["iterations", "inlined"] },
  { text: partialLoop, stepBudget: 59, counters: ["iterations"] },
  { text: stringCalls, stepBudget: 127, counters: ["calls", "direct"] },
  { text: commands, stepBudget: 89, counters: ["iterations", "calls", "specialized"] },
  { text: defaults, stepBudget: 50_000, counters: ["specialized"], noMisses: true },
  { text: regions, stepBudget: 71, counters: ["blocks", "expressions", "inlined"] },
  { text: dense, stepBudget: 30_000, counters: ["iterations"] },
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
    if (cases[index].noMisses) assert.match(report, /misses_total=0\b/);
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
