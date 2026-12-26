import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { benchmarkEnvironment, benchmarkOptions, median, requireBenchmarkEnvironment } from "./lib/benchmark.mjs";

const config = JSON.parse(
  readFileSync(new URL("./performance-suite-baseline.json", import.meta.url), "utf8"),
);
const { runs, warmups } = benchmarkOptions();
assert.equal(config.version, 1, "suite baseline version");
assert.ok(Number.isSafeInteger(config.iterations) && config.iterations > 0);
assert.ok(Number.isSafeInteger(runs) && runs >= 3 && runs % 2 === 1);
requireBenchmarkEnvironment(config.environment);

const build = run("cargo", ["build", "--release", "-q", "-p", "brera-cli", "--message-format=json"]);
const executable = build.stdout.trim().split(/\r?\n/u).filter(Boolean).map(JSON.parse)
  .findLast((message) => message.reason === "compiler-artifact" &&
    message.target?.name === "brera-cli" && message.target.kind?.includes("bin") &&
    typeof message.executable === "string")?.executable;
assert.ok(executable, "Cargo did not report the brera-cli executable");
const samples = new Map(Object.keys(config.workloads).map((name) => [name, []]));
for (let index = -warmups; index < runs; index += 1) {
  const result = run(executable, [
    "bench",
    "suite",
    String(config.iterations),
  ]);
  const report = JSON.parse(result.stdout.trim().split(/\r?\n/u).at(-1) ?? "");
  for (const name of Object.keys(report.workloads)) {
    if (!samples.has(name)) samples.set(name, []);
  }
  for (const [name, values] of samples) {
    const value = report.workloads?.[name]?.runMs;
    assert.ok(Number.isFinite(value) && value >= 0, `${name} runMs`);
    if (index >= 0) values.push(value);
  }
}

let failed = false;
for (const [name, values] of samples) {
  const medianMs = median(values);
  const baselineMs = config.workloads[name];
  if (baselineMs === undefined) {
    console.log(JSON.stringify({ name, samplesMs: values, medianMs, baselineMs: null }));
    continue;
  }
  const limitMs = baselineMs * (1 + config.threshold);
  const passed = medianMs <= limitMs;
  console.log(JSON.stringify({
    name,
    samplesMs: values,
    medianMs,
    baselineMs,
    limitMs,
    passed,
    environment: benchmarkEnvironment({ runs, warmups }),
  }));
  failed ||= !passed;
}
if (failed) process.exitCode = 1;

function run(program, args) {
  const result = spawnSync(program, args, {
    cwd: new URL("..", import.meta.url),
    encoding: "utf8",
    env: { ...process.env, CARGO_BUILD_JOBS: process.env.CARGO_BUILD_JOBS ?? "2" },
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (result.error) throw result.error;
  if (result.status !== 0) throw new Error(`${program} exited with ${result.status}`);
  return result;
}
