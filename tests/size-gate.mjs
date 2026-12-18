import assert from "node:assert/strict";
import { readFile, stat } from "node:fs/promises";

const config = JSON.parse(
  await readFile(new URL("./size-baseline.json", import.meta.url), "utf8"),
);
assert.equal(config.version, 1, "size baseline version");
assert.ok(Number.isSafeInteger(config.baselineBytes) && config.baselineBytes > 0);
assert.ok(Number.isFinite(config.threshold) && config.threshold >= 0);

const bytes = (await stat(new URL("../brera.html", import.meta.url))).size;
const limitBytes = Math.floor(config.baselineBytes * (1 + config.threshold));
const report = {
  bytes,
  baselineBytes: config.baselineBytes,
  limitBytes,
  growth: bytes / config.baselineBytes - 1,
  passed: bytes <= limitBytes,
};
console.log(JSON.stringify(report));
if (!report.passed) process.exitCode = 1;
