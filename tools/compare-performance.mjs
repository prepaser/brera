import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { parseArgs } from "node:util";
import { benchmarkEnvironment, benchmarkOptions, median, pairedComparison } from "../tests/lib/benchmark.mjs";
import { runCaptured } from "../tests/lib/process.mjs";

const { values } = parseArgs({ options: {
  baseline: { type: "string" },
  candidate: { type: "string", default: "target/release/brera-cli" },
  cpu: { type: "string" },
  iterations: { type: "string" },
  help: { type: "boolean" },
} });
if (values.help) {
  console.log("node tools/compare-performance.mjs --baseline PATH [--candidate PATH] [--cpu N] [--iterations N]");
  process.exit(0);
}
assert.ok(values.baseline, "--baseline is required; build both revisions before comparing");
if (values.cpu !== undefined) {
  assert.ok(process.platform === "linux" && /^\d+$/.test(values.cpu), "--cpu requires Linux and a CPU number");
}
const suite = JSON.parse(await readFile(new URL("../tests/performance-suite-baseline.json", import.meta.url), "utf8"));
const scalar = JSON.parse(await readFile(new URL("../tests/performance-baseline.json", import.meta.url), "utf8"));
const iterations = Number(values.iterations ?? suite.iterations);
assert.ok(Number.isSafeInteger(iterations) && iterations > 0, "--iterations must be a positive integer");
const paths = { baseline: resolve(values.baseline), candidate: resolve(values.candidate) };
const hash = async (path) => createHash("sha256").update(await readFile(path)).digest("hex");
const hashes = Object.fromEntries(await Promise.all(Object.entries(paths).map(async ([name, path]) => [name, await hash(path)])));
const { runs, warmups } = benchmarkOptions();
console.log(JSON.stringify({ type: "environment", ...benchmarkEnvironment({ runs, warmups }), cpuAffinity: values.cpu ?? "inherited", binaries: paths, sha256: hashes, iterations }));
let failed = false;
let inconclusive = false;
for (const group of [
  { name: "vm-2m", args: ["bench", "2000000"], threshold: scalar.threshold, keys: ["vm-2m"] },
  { name: "suite", args: ["bench", "suite", String(iterations)], threshold: suite.threshold, keys: Object.keys(suite.workloads) },
]) {
  async function measure() {
    const samples = { baseline: {}, candidate: {} };
    for (let index = -warmups; index < runs; index += 1) {
      for (const version of index % 2 ? ["candidate", "baseline"] : ["baseline", "candidate"]) {
        const command = values.cpu === undefined ? paths[version] : "taskset";
        const args = values.cpu === undefined ? group.args : ["-c", values.cpu, paths[version], ...group.args];
        const result = await runCaptured(command, args);
        assert.equal(result.code, 0, `${version}: ${result.stderr}`);
        const report = JSON.parse(result.stdout.trim().split(/\r?\n/u).at(-1));
        const metrics = group.name === "suite" ? report.workloads : { [group.name]: report };
        for (const name of group.keys) {
          const value = metrics?.[name]?.runMs;
          assert.ok(Number.isFinite(value) && (version === "baseline" ? value > 0 : value >= 0), `${version}/${name} runMs is invalid`);
          if (index >= 0) (samples[version][name] ??= []).push(value);
        }
      }
    }
    return samples;
  }
  const samples = await measure();
  const batch = (source, name) => ({ baseline: source.baseline[name], candidate: source.candidate[name] });
  const needsRetry = group.keys.some((name) => pairedComparison(batch(samples, name), group.threshold).exceeded);
  const retry = needsRetry ? await measure() : null;
  for (const name of group.keys) {
    const baselineMs = median(samples.baseline[name]);
    const candidateMs = median(samples.candidate[name]);
    const { pairedRatio, retryPairedRatio, status } = pairedComparison(batch(samples, name), group.threshold, retry === null ? undefined : batch(retry, name));
    const retrySamplesMs = retry === null ? undefined : { baseline: retry.baseline[name], candidate: retry.candidate[name] };
    console.log(JSON.stringify({ name, baselineMs, candidateMs, pairedRatio, threshold: group.threshold, passed: status === "passed", status, samplesMs: { baseline: samples.baseline[name], candidate: samples.candidate[name] }, ...(retrySamplesMs ? { retryPairedRatio, retrySamplesMs } : {}) }));
    failed ||= status === "failed";
    inconclusive ||= status === "inconclusive";
  }
}
for (const [name, path] of Object.entries(paths)) assert.equal(await hash(path), hashes[name], `${name} binary changed during measurement`);
console.log(JSON.stringify({ type: "environment-end", ...benchmarkEnvironment({ runs, warmups }) }));
if (failed) process.exitCode = 1;
else if (inconclusive) process.exitCode = 2;
