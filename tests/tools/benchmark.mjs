import assert from "node:assert/strict";
import { benchmarkEnvironment, benchmarkOptions, median, pairedComparison, requireBenchmarkEnvironment } from "../lib/benchmark.mjs";
import { chmod, copyFile, mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { delimiter, join, resolve } from "node:path";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";
import { runCaptured } from "../lib/process.mjs";

assert.deepEqual(benchmarkOptions({}), { runs: 9, warmups: 2 });
assert.deepEqual(benchmarkOptions({ BRERA_BENCH_RUNS: "3", BRERA_BENCH_WARMUPS: "0" }), { runs: 3, warmups: 0 });
for (const value of ["", "3x", "3.5", "2", "-3", "Infinity"]) {
  assert.throws(() => benchmarkOptions({ BRERA_BENCH_RUNS: value }));
}
for (const value of ["2x", "-1", "0.5", "Infinity"]) {
  assert.throws(() => benchmarkOptions({ BRERA_BENCH_WARMUPS: value }));
}
assert.equal(median([5, 1, 3]), 3);
assert.equal(median([4, 2]), 3);
assert.throws(() => median([]));
assert.throws(() => median([NaN]));
const batch = (baseline, candidate) => ({ baseline, candidate });
const stable = batch([100, 100, 110], [100, 110, 110]);
const regression = batch([100, 104, 200], [106, 108, 212]);
const tie = batch([100, 100, 100], [105, 105, 105]);
assert.equal(pairedComparison(stable, 0.05).pairedRatio, 1);
assert.equal(median(stable.baseline), 100);
assert.equal(median(stable.candidate), 110);
assert.equal(pairedComparison(stable, 0.05).status, "passed");
assert.equal(pairedComparison(stable, 0.05).exceeded, false);
assert.equal(pairedComparison(regression, 0.05).exceeded, true);
assert.equal(median(regression.baseline), 104);
assert.equal(median(regression.candidate), 108);
assert.equal(pairedComparison(tie, 0.05, tie).status, "passed");
assert.equal(pairedComparison(regression, 0.05, regression).status, "failed");
assert.equal(pairedComparison(regression, 0.05, stable).status, "inconclusive");
assert.equal(pairedComparison(stable, 0.05, regression).status, "inconclusive");
for (const invalid of [batch([0], [1]), batch([NaN], [1]), batch([1], [-1]), batch([1], [Infinity]), batch([1], []), batch([], [])]) {
  assert.throws(() => pairedComparison(invalid, 0.05));
}
const referenceHost = { platform: "linux", arch: "x64", cpu: "reference CPU" };
assert.doesNotThrow(() => requireBenchmarkEnvironment(referenceHost, { ...referenceHost, node: "v1" }));
assert.throws(() => requireBenchmarkEnvironment(referenceHost, { ...referenceHost, cpu: "different CPU" }), /use the paired comparison/);
if (process.platform === "win32") {
  console.log("benchmark configuration ok (POSIX executable fixture skipped on Windows)");
  process.exit(0);
}
const directory = await makeWorkspaceTemp("brera-benchmark-");
try {
  const binary = join(directory, "bench-fixture.cjs");
  const candidate = join(directory, "candidate.cjs");
  const log = join(directory, "calls.jsonl");
  await writeFile(binary, `#!/usr/bin/env node
const fs = require("node:fs");
fs.appendFileSync(process.env.BRERA_BENCH_TEST_LOG, JSON.stringify(process.argv.slice(1)) + "\\n");
const candidate = process.argv[1].endsWith("/candidate.cjs");
const candidateRuns = fs.readFileSync(process.env.BRERA_BENCH_TEST_LOG, "utf8").trim().split("\\n").map(JSON.parse).filter(args => args[0].endsWith("/candidate.cjs")).length;
const slow = process.env.BRERA_BENCH_TEST_SLOW_CANDIDATE || process.env.BRERA_BENCH_TEST_TRANSIENT_SLOW && candidateRuns <= 3;
const runMs = slow && candidate ? 11 : 10;
const workloads = Object.fromEntries(["scalar", "call", "indexed", "character", "expression", "output"].map(name => [name, {runMs}]));
if (process.env.BRERA_BENCH_TEST_MISSING) delete workloads.indexed;
console.log(JSON.stringify(process.argv[3] === "suite" ? {workloads} : {runMs}));
`);
  await chmod(binary, 0o700);
  await copyFile(binary, candidate);
  await chmod(candidate, 0o700);
  const args = [resolve("tools/compare-performance.mjs"), "--baseline", binary, "--candidate", candidate, "--iterations", "12345"];
  const env = { ...process.env, BRERA_BENCH_RUNS: "3", BRERA_BENCH_WARMUPS: "1", BRERA_BENCH_TEST_LOG: log };
  const result = await runCaptured(process.execPath, args, { env });
  assert.equal(result.code, 0, result.stderr);
  const records = result.stdout.trim().split("\n").map(JSON.parse);
  const measurements = records.filter((record) => record.samplesMs);
  assert.equal(measurements.length, 7);
  for (const record of measurements) {
    assert.equal(record.passed, true);
    assert.equal(record.pairedRatio, 1);
    assert.equal(record.samplesMs.baseline.length, 3);
    assert.equal(record.samplesMs.candidate.length, 3);
  }
  const calls = (await readFile(log, "utf8")).trim().split("\n").map(JSON.parse);
  assert.equal(calls.length, 16);
  assert.deepEqual(calls.slice(0, 8).map(([path]) => path), [candidate, binary, binary, candidate, candidate, binary, binary, candidate]);
  for (const [index, [, ...args]] of calls.entries()) {
    assert.deepEqual(args, index < 8 ? ["bench", "2000000"] : ["bench", "suite", "12345"]);
  }
  const invalid = await runCaptured(process.execPath, args, { env: { ...env, BRERA_BENCH_TEST_MISSING: "1" } });
  assert.notEqual(invalid.code, 0);
  assert.match(invalid.stderr, /indexed runMs is invalid/);
  await writeFile(log, "");
  const shorter = { ...env, BRERA_BENCH_WARMUPS: "0" };
  const slower = await runCaptured(process.execPath, args, { env: { ...shorter, BRERA_BENCH_TEST_SLOW_CANDIDATE: "1" } });
  assert.equal(slower.code, 1);
  const slowMeasurements = slower.stdout.trim().split("\n").map(JSON.parse).filter((record) => record.samplesMs);
  assert.equal(slowMeasurements.length, 7);
  for (const record of slowMeasurements) {
    assert.equal(record.status, "failed");
    assert.equal(record.retrySamplesMs.baseline.length, 3);
    assert.equal(record.retrySamplesMs.candidate.length, 3);
  }
  await writeFile(log, "");
  const transient = await runCaptured(process.execPath, args, { env: { ...shorter, BRERA_BENCH_TEST_TRANSIENT_SLOW: "1" } });
  assert.equal(transient.code, 2);
  const transientRecords = transient.stdout.trim().split("\n").map(JSON.parse);
  const transientScalar = transientRecords.find((record) => record.name === "vm-2m");
  assert.equal(transientScalar.status, "inconclusive");
  assert.equal(transientScalar.retrySamplesMs.baseline.length, 3);
  assert.equal(transientScalar.retrySamplesMs.candidate.length, 3);
  const toolDirectory = join(directory, "bin");
  const targetDirectory = join(directory, "custom target");
  const executable = join(targetDirectory, "release", "brera-cli");
  await Promise.all([mkdir(toolDirectory), mkdir(join(targetDirectory, "release"), { recursive: true })]);
  await writeFile(executable, `#!/usr/bin/env node
console.log(JSON.stringify({workloads:Object.fromEntries(["scalar","call","indexed","character","expression","output"].map(name=>[name,{runMs:1}]))}));
`);
  const cargo = join(toolDirectory, "cargo");
  await writeFile(cargo, `#!/usr/bin/env node
console.log(JSON.stringify(process.env.BRERA_BENCH_TEST_NO_ARTIFACT ? {reason:"build-finished",success:true} : {reason:"compiler-artifact",target:{name:"brera-cli",kind:["bin"]},executable:process.env.BRERA_BENCH_TEST_EXECUTABLE}));
`);
  await Promise.all([chmod(executable, 0o700), chmod(cargo, 0o700)]);
  const suiteEnvironment = {
    ...process.env,
    PATH: `${toolDirectory}${delimiter}${process.env.PATH ?? ""}`,
    CARGO_TARGET_DIR: targetDirectory,
    BRERA_BENCH_RUNS: "3",
    BRERA_BENCH_WARMUPS: "0",
    BRERA_BENCH_TEST_EXECUTABLE: executable,
  };
  const suite = await runCaptured(process.execPath, [resolve("tests/performance-suite.mjs")], { env: suiteEnvironment, timeoutMs: 30_000 });
  const expectedEnvironment = JSON.parse(await readFile("tests/performance-suite-baseline.json", "utf8")).environment;
  const actualEnvironment = benchmarkEnvironment({});
  if (["platform", "arch", "cpu"].every((field) => expectedEnvironment[field] === actualEnvironment[field])) {
    assert.equal(suite.code, 0, suite.stderr);
    const suiteRecords = suite.stdout.trim().split("\n").map(JSON.parse);
    assert.equal(suiteRecords.length, 6);
    for (const record of suiteRecords) assert.deepEqual(record.samplesMs, [1, 1, 1]);
    const missingArtifact = await runCaptured(process.execPath, [resolve("tests/performance-suite.mjs")], {
      env: { ...suiteEnvironment, BRERA_BENCH_TEST_NO_ARTIFACT: "1" },
      timeoutMs: 30_000,
    });
    assert.notEqual(missingArtifact.code, 0);
    assert.match(missingArtifact.stderr, /Cargo did not report the brera-cli executable/);
  } else {
    assert.notEqual(suite.code, 0);
    assert.match(suite.stderr, /use the paired comparison on this host/);
  }
} finally {
  await rm(directory, { recursive: true, force: true });
}
console.log("benchmark configuration ok");
