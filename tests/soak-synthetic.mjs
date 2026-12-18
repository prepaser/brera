import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";

import { build } from "esbuild";

import { launchChromium } from "./lib/browser.mjs";

await mkdir("build/runtime", { recursive: true });
await mkdir("build/soak", { recursive: true });
const helper = "build/runtime/soak-synthetic.js";
await build({
  stdin: {
    contents: [
      'export { ConsoleModel } from "./web/runtime/console-model.ts";',
      'export { createRuntimeController, hotReloadRuntime, restoreRuntime, runtimeState, snapshotRuntime } from "./web/runtime/controller.ts";',
    ].join("\n"),
    resolveDir: process.cwd(),
    sourcefile: "soak-synthetic-entry.ts",
  },
  outfile: helper,
  bundle: true,
  format: "iife",
  globalName: "BreraSoak",
  platform: "browser",
  target: "chrome120",
  define: { __BRERA_CORE_HASH__: '"soak-synthetic"' },
});

const browser = await launchChromium();
let report;
try {
  const page = await browser.newPage();
  await page.goto(new URL("../brera.html", import.meta.url).href);
  await page.addScriptTag({ path: helper });
  report = await page.evaluate(async () => {
    const redrawIterations = 10_000;
    const inputIterations = 1_000;
    const model = new BreraSoak.ConsoleModel();
    const generations = [];
    const latencies = [];
    const faults = [];
    let inputEvent = null;
    let halted = false;
    const source = (revision = 0) => ({
      profile: "emuEe",
      sources: [{
        path: "ERB/SOAK.ERB",
        layer: 0,
        text: [
          "#DIM I",
          "@SYSTEM_TITLE",
          `; revision ${revision}`,
          "REDRAW 0",
          `FOR I, 0, ${redrawIterations}`,
          'PRINTBUTTON "redraw", 0',
          "PRINTL",
          "CLEARLINE 1",
          "NEXT",
          "REDRAW 1",
          `FOR I, 0, ${inputIterations + 1}`,
          'PRINTBUTTON "next", 1',
          "PRINTL",
          "INPUT",
          "CLEARLINE 1",
          "NEXT",
          "RETURN",
        ].join("\n") + "\n",
      }],
    });
    const runtime = BreraSoak.createRuntimeController({
      onEvent(event) {
        if (event.type === "outputBatch") model.apply(event.ops);
        if (event.type === "needInput") {
          inputEvent = event;
          generations.push(String(event.generation));
          model.activateChoices(event.generation, event.acceptButtons);
        }
        if (event.type === "fault") faults.push(event.fault);
        if (event.type === "halt") halted = true;
      },
    });
    await runtime.load(source());
    await runtime.start();
    if (!inputEvent) throw new Error("synthetic runtime did not reach input");
    const redrawState = summarizeModel(model);
    for (let revision = 1; revision <= 10; revision += 1) {
      await BreraSoak.hotReloadRuntime(runtime, source(revision));
    }
    const saved = await BreraSoak.snapshotRuntime(runtime);
    for (let iteration = 0; iteration < 5; iteration += 1) {
      if (BreraSoak.runtimeState(runtime) !== "waitingInput") {
        throw new Error(`continuation ${iteration} is ${BreraSoak.runtimeState(runtime)}`);
      }
      try {
        await runtime.submitInput("1");
      } catch (error) {
        throw new Error(`continuation submit ${iteration}: ${error.message}`);
      }
      await waitForState(runtime, "waitingInput");
      await BreraSoak.restoreRuntime(runtime, saved);
    }
    const normalGenerationStart = generations.length;
    for (let iteration = 0; iteration < inputIterations; iteration += 1) {
      if (BreraSoak.runtimeState(runtime) !== "waitingInput") {
        throw new Error(`input ${iteration} is ${BreraSoak.runtimeState(runtime)}`);
      }
      const started = performance.now();
      try {
        await runtime.submitInput("1");
      } catch (error) {
        throw new Error(`input submit ${iteration}: ${error.message}`);
      }
      await waitForState(runtime, "waitingInput");
      latencies.push(performance.now() - started);
    }
    const inspection = await runtime.inspect();
    const finalState = summarizeModel(model);
    await runtime.submitInput("1");
    await waitForState(runtime, "halted");
    runtime.dispose();
    return {
      redrawIterations,
      inputIterations,
      redrawState,
      finalState,
      generations,
      normalGenerations: generations.slice(normalGenerationStart),
      latencies,
      faults,
      halted,
      frames: inspection.frames.length,
    };

    function summarizeModel(value) {
      const lines = value.lines;
      const active = value.activeChoiceGeneration;
      const activeSegments = lines.flatMap((line) => line.segments)
        .filter((segment) => segment.inputGeneration === active);
      return {
        rows: lines.length,
        transientRows: lines.filter((line) => line.transient).length,
        activeGeneration: active,
        activeChoices: activeSegments.length,
      };
    }

    async function waitForState(target, expected) {
      const started = performance.now();
      while (performance.now() - started < 5_000) {
        const state = BreraSoak.runtimeState(target);
        if (state === expected) return;
        if (state === "faulted") throw new Error("runtime faulted while waiting for state");
        await new Promise((resolve) => setTimeout(resolve, 0));
      }
      throw new Error(`runtime did not reach ${expected}`);
    }
  });
} finally {
  await browser.close();
}

assert.equal(report.faults.length, 0);
assert.equal(report.halted, true);
assert.ok(report.redrawState.rows <= 3, `redraw retained ${report.redrawState.rows} rows`);
assert.ok(report.redrawState.transientRows <= 1);
assert.ok(report.finalState.rows <= 3, `input loop retained ${report.finalState.rows} rows`);
assert.equal(
  new Set(report.normalGenerations).size,
  report.normalGenerations.length,
  "input generation was reused during forward execution",
);
assert.ok(report.normalGenerations.length >= report.inputIterations - 1);
const split = Math.max(1, Math.floor(report.latencies.length / 4));
const first = median(report.latencies.slice(0, split));
const last = median(report.latencies.slice(-split));
assert.ok(last <= Math.max(first * 1.5, first + 0.25), `input latency regressed ${first}ms -> ${last}ms`);

const summary = {
  version: 1,
  redrawIterations: report.redrawIterations,
  inputIterations: report.inputIterations,
  generations: report.generations.length,
  rows: report.finalState.rows,
  transientRows: report.finalState.transientRows,
  latencyMs: { firstQuartileMedian: first, lastQuartileMedian: last },
};
await writeFile("build/soak/synthetic.json", `${JSON.stringify(summary, null, 2)}\n`);
console.log(`synthetic soak ok: ${report.redrawIterations} redraws, ${report.inputIterations} inputs`);

function median(values) {
  const sorted = [...values].sort((left, right) => left - right);
  const middle = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0
    ? (sorted[middle - 1] + sorted[middle]) / 2
    : sorted[middle];
}
