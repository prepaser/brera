import assert from "node:assert/strict";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { tmpdir } from "node:os";

import {
  durableRename,
  formatWindowsProcessStartTime,
  linuxProcessStartTime,
  ownerAlive,
  ownerStatus,
  processScope,
  processIsRunning,
  syncDirectory,
  syncFile,
} from "../../tools/process-files.mjs";

const directory = await mkdtemp(join(tmpdir(), "brera-process-files-"));
try {
  const source = join(directory, "source");
  const destination = join(directory, "destination");
  await writeFile(source, "durable");
  await syncFile(source);
  await durableRename(source, destination);
  await syncDirectory(directory);
  assert.equal(await readFile(destination, "utf8"), "durable");
  assert.equal(processIsRunning(process.pid), true);
  if (process.platform === "linux") assert.equal(typeof await linuxProcessStartTime(process.pid), "string");
  assert.equal(formatWindowsProcessStartTime("132456789012345678"), "01d694bf712b734e");
  assert.equal(formatWindowsProcessStartTime("0"), null);
  assert.equal(formatWindowsProcessStartTime("not-a-filetime"), null);
  assert.equal(formatWindowsProcessStartTime("18446744073709551616"), null);
  if (process.platform === "linux") assert.equal(typeof await processScope(), "string");
  assert.equal(ownerAlive({ startTime: "boot-1", scope: "scope-1" }, { running: true, actualStartTime: "boot-1", currentScope: "scope-1", ageMs: 999, leaseMs: 1 }), true);
  assert.equal(ownerAlive({ startTime: "boot-1" }, { running: true, actualStartTime: "boot-1", ageMs: 999, leaseMs: 1 }), true);
  assert.equal(ownerAlive({ startTime: "" }, { running: true, actualStartTime: "boot-1", ageMs: 999, leaseMs: 1 }), false);
  assert.equal(ownerAlive({ startTime: "boot-1", scope: "scope-1" }, { running: true, actualStartTime: "boot-2", currentScope: "scope-1", ageMs: 0, leaseMs: 1 }), false);
  assert.equal(ownerAlive({ startTime: null }, { running: true, actualStartTime: null, ageMs: 999, leaseMs: 1000 }), false);
  assert.equal(ownerAlive({ startTime: null }, { running: true, actualStartTime: null, ageMs: 1000, leaseMs: 1000 }), false);
  assert.equal(ownerStatus({ startTime: "boot-1" }, { running: false, actualStartTime: null, ageMs: 999, leaseMs: 1000 }), "unknown");
  assert.equal(ownerStatus({ startTime: "boot-1", scope: "scope-1" }, { running: false, actualStartTime: null, currentScope: "scope-1", ageMs: 999, leaseMs: 1000 }), "dead");
  assert.equal(ownerStatus({ startTime: "boot-1", scope: "scope-1" }, { running: false, actualStartTime: "boot-2", currentScope: "scope-1", ageMs: 0, leaseMs: 1000 }), "mismatch");
  assert.equal(ownerStatus({ startTime: "boot-1", scope: "scope-1" }, { running: false, actualStartTime: "boot-2", currentScope: "scope-2", ageMs: 0, leaseMs: 1000 }), "unknown");
  assert.equal(ownerStatus({ startTime: "boot-1", scope: "scope-1" }, { running: true, actualStartTime: null, currentScope: "scope-2", ageMs: 1000, leaseMs: 1000 }), "unknown");
  assert.equal(ownerStatus({ startTime: "boot-1" }, { running: false, actualStartTime: null, ageMs: 1000, leaseMs: 1000 }), "dead");
} finally {
  await rm(directory, { recursive: true, force: true });
}

console.log("process files ok");
