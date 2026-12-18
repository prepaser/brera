import { readFileSync } from "node:fs";
import { spawnSync } from "node:child_process";
import { benchmarkEnvironment, benchmarkOptions, median, requireBenchmarkEnvironment } from "./lib/benchmark.mjs";

const baselinePath = new URL("./performance-baseline.json", import.meta.url);
const config = JSON.parse(readFileSync(baselinePath, "utf8"));
const { runs, warmups } = benchmarkOptions();
if (config.version !== 1 || !Number.isFinite(config.threshold)) {
  throw new Error("unsupported performance baseline");
}
requireBenchmarkEnvironment(config.environment);

let failed = false;
for (const benchmark of config.benchmarks) {
  const [program, ...args] = benchmark.command;
  for (let index = 0; index < warmups; index += 1) run(program, args, benchmark.metric);
  const samples = Array.from({ length: runs }, () => run(program, args, benchmark.metric));
  const medianMs = median(samples);
  const limitMs = benchmark.baselineMs * (1 + config.threshold);
  const result = {
    name: benchmark.name,
    metric: benchmark.metric,
    samplesMs: samples,
    medianMs,
    baselineMs: benchmark.baselineMs,
    limitMs,
    passed: medianMs <= limitMs,
    environment: benchmarkEnvironment({ runs, warmups }),
  };
  console.log(JSON.stringify(result));
  failed ||= !result.passed;
}

if (failed) {
  process.exitCode = 1;
}

function run(program, args, metric) {
  const result = spawnSync(program, args, {
    cwd: new URL("..", import.meta.url),
    encoding: "utf8",
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (result.error) throw result.error;
  if (result.status !== 0) {
    throw new Error(`${program} exited with ${result.status}`);
  }
  const lines = result.stdout.trim().split(/\r?\n/u);
  const value = JSON.parse(lines.at(-1) ?? "");
  if (!Number.isFinite(value[metric]) || value[metric] < 0) {
    throw new Error(`${metric} is missing from benchmark output`);
  }
  return value[metric];
}
