import assert from "node:assert/strict";
import { cpus, loadavg } from "node:os";

export function benchmarkOptions(env = process.env) {
  const runs = Number(env.BRERA_BENCH_RUNS ?? "9");
  const warmups = Number(env.BRERA_BENCH_WARMUPS ?? "2");
  assert.ok(Number.isSafeInteger(runs) && runs >= 3 && runs % 2 === 1,
    "BRERA_BENCH_RUNS must be an odd integer of at least 3");
  assert.ok(Number.isSafeInteger(warmups) && warmups >= 0,
    "BRERA_BENCH_WARMUPS must be a non-negative integer");
  return { runs, warmups };
}

export function median(values) {
  assert.ok(values.length > 0 && values.every((value) => Number.isFinite(value) && value >= 0));
  const sorted = values.toSorted((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 ? sorted[mid] : (sorted[mid - 1] + sorted[mid]) / 2;
}

export function pairedComparison(samples, threshold, retry) {
  const ratio = (batch) => {
    assert.ok(batch.baseline.length === batch.candidate.length && batch.baseline.length > 0);
    assert.ok(batch.baseline.every((value) => Number.isFinite(value) && value > 0));
    assert.ok(batch.candidate.every((value) => Number.isFinite(value) && value >= 0));
    return median(batch.baseline.map((value, index) => batch.candidate[index] / value));
  };
  const pairedRatio = ratio(samples);
  const retryPairedRatio = retry === undefined ? undefined : ratio(retry);
  const exceeded = pairedRatio > 1 + threshold;
  const retryExceeded = retryPairedRatio !== undefined && retryPairedRatio > 1 + threshold;
  const status = exceeded && retryExceeded ? "failed" : exceeded || retryExceeded ? "inconclusive" : "passed";
  return { pairedRatio, retryPairedRatio, exceeded, status };
}

export function benchmarkEnvironment(options) {
  return {
    ...options,
    platform: process.platform,
    arch: process.arch,
    node: process.version,
    cpu: cpus()[0]?.model ?? "unknown",
    loadAverage: loadavg(),
  };
}

export function requireBenchmarkEnvironment(expected, actual = benchmarkEnvironment({})) {
  assert.ok(expected && typeof expected === "object", "performance baseline environment is missing");
  for (const field of ["platform", "arch", "cpu"]) {
    assert.equal(typeof expected[field], "string", `performance baseline ${field} is missing`);
    assert.equal(actual[field], expected[field], `performance baseline ${field} differs; use the paired comparison on this host`);
  }
}
