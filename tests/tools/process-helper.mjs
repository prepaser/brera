import assert from "node:assert/strict";
import { randomUUID } from "node:crypto";
import { EventEmitter } from "node:events";
import { readFile, rm } from "node:fs/promises";
import { join, resolve } from "node:path";
import { mock } from "node:test";

import { runCaptured, runCommand } from "../lib/process.mjs";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";
import { terminateWindowsTree } from "../../tools/process-tree.mjs";

const taskkill = new EventEmitter();
let taskkillArgs;
let fallbackSignal;
const treeResult = await terminateWindowsTree(
  { pid: 123, exitCode: null, signalCode: null, kill: (signal) => { fallbackSignal = signal; return true; } },
  true,
  (command, args, options) => {
    taskkillArgs = [command, args, options];
    queueMicrotask(() => taskkill.emit("exit", 0, null));
    return taskkill;
  },
);
assert.deepEqual(taskkillArgs, ["taskkill", ["/pid", "123", "/t", "/f"], { stdio: "ignore", windowsHide: true }]);
assert.deepEqual(treeResult, { ok: true, treeUnknown: false });
assert.equal(fallbackSignal, undefined);

let taskkillStarted = false;
const exitedTreeResult = await terminateWindowsTree(
  { pid: 124, exitCode: 0, signalCode: null, kill() { throw new Error("must not kill exited process"); } },
  true,
  () => {
    taskkillStarted = true;
    throw new Error("must not taskkill exited process");
  },
);
assert.equal(taskkillStarted, false);
assert.equal(exitedTreeResult.ok, false);
assert.equal(exitedTreeResult.treeUnknown, true);

const failedTaskkill = new EventEmitter();
let fallbackCount = 0;
const failedTreeResult = await terminateWindowsTree(
  { pid: 125, exitCode: null, signalCode: null, kill() { fallbackCount += 1; return true; } },
  true,
  () => {
    queueMicrotask(() => failedTaskkill.emit("exit", 1, null));
    queueMicrotask(() => failedTaskkill.emit("error", new Error("late taskkill error")));
    return failedTaskkill;
  },
);
assert.equal(fallbackCount, 1);
assert.equal(failedTreeResult.ok, false);

mock.timers.enable({ apis: ["setTimeout"] });
try {
  const stalledTaskkill = new EventEmitter();
  const signals = [];
  let killerUnrefs = 0;
  stalledTaskkill.unref = () => { killerUnrefs += 1; };
  stalledTaskkill.kill = (signal) => {
    signals.push(["taskkill", signal]);
    queueMicrotask(() => stalledTaskkill.emit("exit", null, signal));
    return true;
  };
  const termination = terminateWindowsTree(
    { pid: 126, exitCode: null, signalCode: null, kill(signal) { signals.push(["child", signal]); return true; } },
    true,
    () => stalledTaskkill,
  );
  mock.timers.tick(2_000);
  const result = await termination;
  assert.equal(result.ok, false);
  assert.equal(result.treeUnknown, true);
  assert.match(result.error.message, /timeout/);
  assert.deepEqual(signals, [["taskkill", "SIGKILL"], ["child", "SIGKILL"]]);
  assert.equal(killerUnrefs, 1);
  stalledTaskkill.emit("error", new Error("late taskkill error"));
  assert.equal(signals.length, 2);
} finally {
  mock.timers.reset();
}

const cwd = resolve(".");
const env = { ...process.env, BRERA_PROCESS_HELPER: "explicit-env" };

const success = await runCaptured(
  process.execPath,
  ["-e", "process.stdout.write(process.cwd() + '\\n' + process.env.BRERA_PROCESS_HELPER)"],
  { cwd, env },
);
assert.equal(success.code, 0);
assert.equal(success.signal, null);
assert.equal(success.stdout, `${cwd}\nexplicit-env`);
assert.equal(success.stderr, "");

await assert.rejects(
  runCommand(process.execPath, ["-e", "process.stderr.write('expected failure'); process.exit(7)"], { cwd, env }),
  (error) => {
    assert.equal(error.name, "ProcessExitError");
    assert.equal(error.result.code, 7);
    return true;
  },
);

const signal = await runCaptured(
  process.execPath,
  ["-e", "process.kill(process.pid, 'SIGTERM')"],
  { cwd, env },
);
assert.equal(signal.code, null);
assert.equal(signal.signal, "SIGTERM");

const largeBytes = 9 * 1024 * 1024;
const large = await runCaptured(
  process.execPath,
  ["-e", `process.stdout.write('x'.repeat(${largeBytes}))`],
  { cwd, env, maxOutputBytes: 64 * 1024 * 1024 },
);
assert.equal(large.code, 0);
assert.equal(large.stdout.length, largeBytes);

const close = await runCaptured(
  process.execPath,
  [
    "-e",
    "const {spawn}=require('node:child_process'); const child=spawn(process.execPath,['-e',\"setTimeout(()=>process.stdout.write('late'),40)\"],{stdio:['ignore','inherit','inherit']}); child.unref(); process.exit(0)",
  ],
  { cwd, env },
);
assert.equal(close.code, 0);
assert.equal(close.stdout, "late");

await assert.rejects(
  runCaptured(
    process.execPath,
    ["-e", "process.on('SIGTERM', () => {}); process.stdout.write('x'.repeat(32)); setInterval(() => {}, 1000)"],
    { cwd, env, maxOutputBytes: 8 },
  ),
  (error) => {
    assert.equal(error.name, "ProcessOutputLimitError");
    assert.equal(error.result.signal, "SIGKILL");
    assert.equal(Buffer.byteLength(error.result.stdout) <= 8, true);
    return true;
  },
);

if (process.platform !== "win32") {
  const directory = await makeWorkspaceTemp("process-helper-");
  const pidFile = join(directory, "descendant.pid");
  const marker = `brera-process-child-${randomUUID()}`;
  const childSource = `process.on('SIGTERM',()=>{}); /* ${marker} */ process.stdout.write('ready'); setInterval(()=>{},1000)`;
  const parentSource = `const {spawn}=require('node:child_process'); const fs=require('node:fs'); const child=spawn(process.execPath,['-e',${JSON.stringify(childSource)}],{stdio:['ignore','pipe','ignore']}); fs.writeFileSync(${JSON.stringify(`${pidFile}.tmp`)},String(child.pid)); fs.renameSync(${JSON.stringify(`${pidFile}.tmp`)},${JSON.stringify(pidFile)}); child.stdout.once('data',()=>process.stdout.write(String(child.pid))); setInterval(()=>{},1000)`;
  let descendant;
  try {
    const timedOut = await runCaptured(
      process.execPath,
      ["-e", parentSource],
      { cwd, env, timeoutMs: 2_000 },
    ).then(
      () => assert.fail("timed child unexpectedly exited"),
      (error) => error,
    );
    assert.equal(timedOut.name, "ProcessTimeoutError");
    assert.ok(["SIGTERM", "SIGKILL"].includes(timedOut.result.signal));
    descendant = Number(timedOut.result.stdout);
    assert.ok(Number.isSafeInteger(descendant) && descendant > 0, "child did not acknowledge readiness");
    let alive = true;
    for (let index = 0; index < 100 && alive; index += 1) {
      try {
        process.kill(descendant, 0);
      } catch {
        alive = false;
        break;
      }
      await new Promise((resolve) => setTimeout(resolve, 10));
    }
    assert.equal(alive, false, "timeout left a child process running");
    descendant = undefined;
    await rm(pidFile, { force: true });
  } finally {
    if (!descendant) {
      try { descendant = Number((await readFile(pidFile, "utf8")).trim()); } catch {}
    }
    if (Number.isSafeInteger(descendant) && descendant > 0) {
      let owned = true;
      if (process.platform === "linux") {
        try { owned = (await readFile(`/proc/${descendant}/cmdline`, "utf8")).includes(marker); } catch { owned = false; }
      }
      if (owned) try { process.kill(descendant, "SIGKILL"); } catch {}
    }
    await rm(directory, { recursive: true, force: true });
  }
}

console.log("process helper ok");
