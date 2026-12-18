import assert from "node:assert/strict";
import { rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

import { runCaptured } from "./lib/process.mjs";
import { makeWorkspaceTemp } from "./lib/workspace-temp.mjs";

const root = resolve(".");
const build = await runCaptured("cargo", ["build", "--quiet", "-p", "brera-cli"], {
  cwd: root,
  timeoutMs: Number(process.env.BRERA_TRACE_COMPILE_TIMEOUT_MS ?? 180_000),
  maxOutputBytes: 12 * 1024 * 1024,
});
assert.equal(build.code, 0, build.stderr);
const target = resolve(root, process.env.CARGO_TARGET_DIR ?? "target");
const traceExecutable = join(target, "debug", process.platform === "win32" ? "brera-cli.exe" : "brera-cli");
const temporary = await makeWorkspaceTemp("brera-trace-");

async function captureTrace(path, options = []) {
  const timeoutIndex = options.indexOf("--timeout-ms");
  const timeoutMs = timeoutIndex < 0 ? 30_000 : Number(options[timeoutIndex + 1]);
  return runCaptured(
    traceExecutable,
    ["trace", path, ...options],
    { cwd: root, timeoutMs: timeoutMs + 1_000, maxOutputBytes: 12 * 1024 * 1024 },
  );
}

async function runTrace(path, options = []) {
  const result = await captureTrace(path, options);
  assert.equal(result.code, 0, result.stderr);
  return JSON.parse(result.stdout);
}

async function assertExactTraceLimit(path) {
  const baseline = await captureTrace(path);
  assert.equal(baseline.code, 0, baseline.stderr);
  const exactSize = Buffer.byteLength(baseline.stdout);
  const accepted = await runTrace(path, ["--max-output-bytes", String(exactSize)]);
  assert.equal(accepted.status, "halt");
  const rejected = await captureTrace(path, [
    "--max-output-bytes",
    String(exactSize - 1),
  ]);
  assert.equal(rejected.code, 0, rejected.stderr);
  assert.equal(JSON.parse(rejected.stdout).fault.code, "E_TRACE_OUTPUT_LIMIT");
}

try {
  const unsupportedFixture = join(temporary, "unsupported-version.json");
  await writeFile(unsupportedFixture, JSON.stringify({ version: 2, sources: [] }));
  const unsupported = await captureTrace(unsupportedFixture);
  assert.equal(unsupported.code, 2);
  assert.match(unsupported.stderr, /unsupported trace fixture version 2/);

  const unicodeFixture = join(temporary, "unicode-identifiers.json");
  await writeFile(unicodeFixture, JSON.stringify({
    version: 1,
    entry: "τ",
    sources: [{
      path: "ERB/UNICODE.ERB",
      text: "#DIM σ\n@τ\nσ = 7\nRETURN\n",
      layer: 0,
    }],
    inspect: ["σ", "Σ"],
  }));
  const unicode = await runTrace(unicodeFixture);
  assert.equal(unicode.status, "halt");
  assert.deepEqual(unicode.variables, {
    "σ": { type: "int", value: "7" },
    "Σ": { type: "int", value: "7" },
  });

  const preciseFixture = join(temporary, "precise.json");
  await writeFile(preciseFixture, JSON.stringify({
    version: 1,
    entry: "TEST",
    sources: [{
      path: "ERB/TEST.ERB",
      text: [
        "#DIM NUMBER",
        "#DIMS TEXT",
        "@TEST",
        "INPUT",
        "NUMBER = RESULT",
        "INPUTS",
        "TEXT '= RESULTS",
        "PRINTVL NUMBER",
        "PRINTS TEXT",
        "PRINTBUTTON \"large\", NUMBER",
        "RETURN",
      ].join("\n"),
      layer: 0,
    }],
    inputs: [
      { type: "int", value: "9007199254740993" },
      { type: "string", units: [0xd800] },
    ],
    inspect: ["NUMBER", "TEXT"],
  }));
  const precise = await runTrace(preciseFixture);
  assert.equal(precise.version, 1);
  assert.equal(precise.status, "halt");
  assert.deepEqual(precise.inputs, [
    { type: "int", value: "9007199254740993" },
    { type: "string", units: [0xd800] },
  ]);
  assert.deepEqual(precise.variables, {
    NUMBER: { type: "int", value: "9007199254740993" },
    TEXT: { type: "string", units: [0xd800] },
  });
  assert.ok(precise.outputLineUnits.some((units) => units.includes(0xd800)));
  assert.ok(precise.outputOps.some((op) => ["text", "plainText"].includes(op.op)
    && op.text.units.includes(0xd800)));
  assert.ok(precise.outputOps.some((op) => op.op === "button"
    && op.value.type === "int"
    && op.value.value === "9007199254740993"));

  const largeRuleFixture = join(temporary, "large-rule.json");
  await writeFile(largeRuleFixture, JSON.stringify({
    version: 1,
    entry: "TEST",
    sources: [{
      path: "ERB/TEST.ERB",
      text: `@TEST\nCUSTOMDRAWLINE ${"a".repeat(1000)}\nRETURN\n`,
      layer: 0,
    }],
  }));
  await assertExactTraceLimit(largeRuleFixture);

  const largeFontFixture = join(temporary, "large-font.json");
  await writeFile(largeFontFixture, JSON.stringify({
    version: 1,
    entry: "TEST",
    sources: [{
      path: "ERB/TEST.ERB",
      text: `@TEST\nSETFONT "${"a".repeat(1000)}"\nRETURN\n`,
      layer: 0,
    }],
  }));
  await assertExactTraceLimit(largeFontFixture);

  const largeInputFixture = join(temporary, "large-input.json");
  await writeFile(largeInputFixture, JSON.stringify({
    version: 1,
    entry: "TEST",
    sources: [{
      path: "ERB/TEST.ERB",
      text: "#DIMS TEXT\n@TEST\nINPUTS\nTEXT '= RESULTS\nRETURN\n",
      layer: 0,
    }],
    inputs: [{ type: "string", units: Array(1000).fill(97) }],
    inspect: ["TEXT", "TEXT"],
  }));
  await assertExactTraceLimit(largeInputFixture);

  const nestedHtmlFixture = join(temporary, "nested-html-island.json");
  await writeFile(nestedHtmlFixture, JSON.stringify({
    version: 1,
    entry: "TEST",
    sources: [{
      path: "ERB/TEST.ERB",
      text: '@TEST\nHTML_PRINT_ISLAND "<b>A</b>"\nRETURN\n',
      layer: 0,
    }],
  }));
  await assertExactTraceLimit(nestedHtmlFixture);

  const fixture = resolve(root, "tests/trace-basic.json");
  const trace = await runTrace(fixture);
  assert.equal(trace.version, 1);
  assert.equal(trace.status, "halt");
  assert.equal(trace.variables.X.type, "int");

  const htmlHostFixture = join(temporary, "html-host.json");
  const html = "a".repeat(43);
  await writeFile(htmlHostFixture, JSON.stringify({
    version: 1,
    entry: "TEST",
    sources: [{
      path: "ERB/TEST.ERB",
      text: `@TEST\nPRINTVL HTML_STRINGLEN("${html}")\nRETURN\n`,
      layer: 0,
    }],
  }));
  const htmlHost = await runTrace(htmlHostFixture, ["--max-output-bytes", "512"]);
  assert.equal(htmlHost.fault.code, "E_TRACE_HOST");
  assert.equal(htmlHost.hostRequest.kind, "htmlLayout");
  assert.equal(htmlHost.hostRequest.html, html);

  const pathHostFixture = join(temporary, "path-host.json");
  await writeFile(pathHostFixture, JSON.stringify({
    version: 1,
    entry: "TEST",
    sources: [{
      path: "ERB/TEST.ERB",
      text: '@TEST\nPRINTSL LOADTEXT("data/notes.txt")\nRETURN\n',
      layer: 0,
    }],
  }));
  const pathHost = await runTrace(pathHostFixture, ["--max-output-bytes", "512"]);
  assert.equal(pathHost.fault.code, "E_TRACE_HOST");
  assert.equal(pathHost.hostRequest.kind, "readFile");
  assert.equal(pathHost.hostRequest.path, "data/notes.txt");

  const rejectedLimit = await runCaptured(
    traceExecutable,
    ["trace", fixture, "--max-output-bytes", "1"],
    { cwd: root, timeoutMs: 31_000, maxOutputBytes: 1024 },
  );
  assert.equal(rejectedLimit.code, 2);
  assert.equal(rejectedLimit.stdout, "");
  assert.match(rejectedLimit.stderr, /at least 512/u);

  const limitedFixture = join(temporary, "limited.json");
  await writeFile(limitedFixture, JSON.stringify({
    version: 1,
    sources: [{
      path: "ERB/TEST.ERB",
      text: "@TEST\nWHILE 1\nPRINTS \"x\"\nWEND\n",
      layer: 0,
    }],
  }));
  const limited = await runTrace(limitedFixture, [
    "--max-instructions", "100000",
    "--max-output-bytes", "1024",
    "--timeout-ms", "30000",
  ]);
  assert.equal(limited.status, "fault");
  assert.equal(limited.fault.code, "E_TRACE_OUTPUT_LIMIT");
  assert.equal(limited.version, 1);

  const instructionLimited = await runTrace(limitedFixture, [
    "--max-instructions", "16",
  ]);
  assert.equal(instructionLimited.fault.code, "E_TRACE_INSTRUCTION_LIMIT");

  const timeoutFixture = join(temporary, "timeout.json");
  await writeFile(timeoutFixture, JSON.stringify({
    version: 1,
    sources: [{ path: "ERB/TEST.ERB", text: "@TEST\nWHILE 1\nWEND\n", layer: 0 }],
  }));
  const timedOut = await runTrace(timeoutFixture, [
    "--max-instructions", "100000000",
    "--timeout-ms", "1",
  ]);
  assert.equal(timedOut.fault.code, "E_TRACE_TIMEOUT");

} finally {
  await rm(temporary, { recursive: true, force: true });
}

console.log("trace ok");
