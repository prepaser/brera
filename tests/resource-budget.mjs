import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readFile } from "node:fs/promises";
import { mock } from "node:test";
import { build } from "esbuild";

import {
  parseArguments,
  processTreeRss,
  processTreeMemory,
  runBudgeted,
} from "../tools/run-budgeted.mjs";

assert.deepEqual(
  parseArguments([
    "--name", "fixture", "--wall-ms", "1000", "--rss-mib", "64", "--cpus", "2",
    "--", "node", "fixture.mjs",
  ]),
  {
    name: "fixture",
    wallMs: 1000,
    rssBytes: 64 * 1024 * 1024,
    cpus: 2,
    sampleMs: 250,
    output: undefined,
    command: "node",
    arguments: ["fixture.mjs"],
  },
);

const child = spawn(process.execPath, ["-e", "setTimeout(() => {}, 5000)"], { stdio: "ignore" });
try {
  await new Promise((resolve) => setTimeout(resolve, 50));
  assert.ok(await processTreeRss(child.pid) > 0);
} finally {
  if (child.exitCode === null) child.kill("SIGKILL");
  if (child.exitCode === null && child.signalCode === null) {
    await new Promise((resolve) => child.once("close", resolve));
  }
}

if (process.platform === "linux") {
  const workerSource = [
    "const { parentPort } = require('node:worker_threads');",
    "const { spawn } = require('node:child_process');",
    "const child = spawn(process.execPath, ['-e', 'const b = Buffer.alloc(64 * 1024 * 1024, 1); setTimeout(() => {}, 2000)'], { stdio: 'ignore' });",
    "child.once('spawn', () => parentPort.postMessage(child.pid));",
    "setInterval(() => {}, 1000);",
  ].join("\n");
  const parentSource = [
    "const { Worker } = require('node:worker_threads');",
    `const worker = new Worker(${JSON.stringify(workerSource)}, { eval: true });`,
    "worker.on('message', (pid) => process.stdout.write(String(pid) + '\\n'));",
    "setInterval(() => {}, 1000);",
  ].join("\n");
  const workerChild = spawn(process.execPath, ["-e", parentSource], {
    stdio: ["ignore", "pipe", "pipe"],
    detached: process.platform === "linux",
  });
  workerChild.stdout.setEncoding("utf8");
  workerChild.stderr.setEncoding("utf8");
  let errorOutput = "";
  workerChild.stderr.on("data", (data) => { errorOutput += data; });
  let grandchildPid;
  try {
    grandchildPid = await new Promise((resolve, reject) => {
      let settled = false;
      let timeout;
      function finish(callback, value) {
        if (settled) return;
        settled = true;
        clearTimeout(timeout);
        workerChild.stdout.off("data", onData);
        workerChild.off("error", onError);
        workerChild.off("exit", onExit);
        callback(value);
      }
      let output = "";
      function onData(data) {
        output += data;
        const end = output.indexOf("\n");
        if (end >= 0) finish(resolve, Number(output.slice(0, end)));
      }
      function onError(error) { finish(reject, error); }
      function onExit(code, signal) {
        finish(reject, new Error(
          `worker child exited (${signal ?? code})${errorOutput.trim() ? `: ${errorOutput.trim()}` : ""}`,
        ));
      }
      timeout = setTimeout(() => finish(reject, new Error(
        `worker child did not start${errorOutput.trim() ? `: ${errorOutput.trim()}` : ""}`,
      )), 2_000);
      workerChild.stdout.on("data", onData);
      workerChild.once("error", onError);
      workerChild.once("exit", onExit);
    });
    assert.ok(Number.isSafeInteger(grandchildPid) && grandchildPid > 0);
    const status = await readFile(`/proc/${workerChild.pid}/status`, "utf8");
    const rootRss = Number(/^VmRSS:\s+(\d+)\s+kB$/mu.exec(status)?.[1] ?? 0) * 1024;
    const deadline = Date.now() + 2_000;
    let treeRss = rootRss;
    while (treeRss - rootRss < 32 * 1024 * 1024 && Date.now() < deadline) {
      treeRss = await processTreeRss(workerChild.pid);
      if (treeRss - rootRss >= 32 * 1024 * 1024) break;
      await new Promise((resolve) => setTimeout(resolve, 20));
    }
    assert.ok(treeRss - rootRss >= 32 * 1024 * 1024, `worker subprocess RSS was not measured: ${treeRss} - ${rootRss}`);
  } finally {
    if (process.platform === "linux" && workerChild.pid) {
      try { process.kill(-workerChild.pid, "SIGKILL"); } catch {}
    } else {
      if (workerChild.exitCode === null) workerChild.kill("SIGKILL");
      if (Number.isSafeInteger(grandchildPid)) {
        try { process.kill(grandchildPid, "SIGKILL"); } catch {}
      }
    }
    if (workerChild.exitCode === null && workerChild.signalCode === null) {
      await new Promise((resolve) => workerChild.once("close", resolve));
    }
  }
}

await build({
  entryPoints: ["tools/run-budgeted.mjs"],
  outfile: "build/soak/run-budgeted-windows.mjs",
  bundle: true,
  format: "esm",
  platform: "node",
  define: {
    "process.platform": '"win32"',
    "performance.now": "Date.now",
  },
  plugins: [{
    name: "mock-child-process",
    setup(plugin) {
      plugin.onResolve({ filter: /^node:child_process$/ }, () => ({
        path: "mock-child-process",
        namespace: "mock",
      }));
      plugin.onLoad({ filter: /.*/, namespace: "mock" }, () => ({
        loader: "js",
        contents: [
          'import { EventEmitter } from "node:events";',
          "const state = () => globalThis.__breraWindowsBudgetMock;",
          "export function spawn(command) {",
          "  if (command === 'taskkill') {",
          "    const killer = new EventEmitter();",
          "    killer.kill = (signal) => { state().killerSignals.push(signal); return true; };",
          "    if (state().taskkill === 'success') queueMicrotask(() => killer.emit('exit', 0, null));",
          "    return killer;",
          "  }",
          "  const child = new EventEmitter();",
          "  child.pid = 1234; child.exitCode = null; child.signalCode = null;",
          "  child.kill = (signal) => { state().childSignals.push(signal); return state().childKill; };",
          "  child.unref = () => { state().unrefCount += 1; };",
          "  state().child = child; return child;",
          "}",
          "export function spawnSync() { return { status: 1 }; }",
        ].join("\n"),
      }));
    },
  }],
});

const windowsBudget = await import(new URL("../build/soak/run-budgeted-windows.mjs", import.meta.url));
for (const scenario of [
  { name: "budget-windows-taskkill-timeout", taskkill: "stall", childKill: false },
  { name: "budget-windows-child-stall", taskkill: "success", childKill: true },
]) {
  const state = { ...scenario, killerSignals: [], childSignals: [], unrefCount: 0 };
  globalThis.__breraWindowsBudgetMock = state;
  mock.timers.enable({ apis: ["setTimeout", "setInterval", "Date"] });
  try {
    const resultPromise = windowsBudget.runBudgeted({
      name: scenario.name,
      wallMs: 1,
      rssBytes: 512 * 1024 * 1024,
      cpus: 1,
      sampleMs: 100,
      output: `build/soak/${scenario.name}.json`,
      command: "fixture",
      arguments: [],
    });
    mock.timers.tick(100);
    await Promise.resolve();
    mock.timers.tick(2_000);
    await Promise.resolve();
    mock.timers.tick(5_000);
    const result = await resultPromise;
    assert.equal(result.status, 1);
    assert.equal(result.report.cleanupScopeDrained, false);
    assert.equal(state.unrefCount, 1);
    assert.ok(result.report.elapsedMs <= 7_100);
    if (scenario.taskkill === "stall") {
      assert.deepEqual(state.killerSignals, ["SIGKILL"]);
      assert.deepEqual(state.childSignals, ["SIGKILL"]);
    } else {
      assert.deepEqual(state.killerSignals, []);
      assert.deepEqual(state.childSignals, []);
    }
  } finally {
    mock.timers.reset();
    delete globalThis.__breraWindowsBudgetMock;
  }
}

const completed = await runBudgeted({
  name: "budget-complete",
  wallMs: 2_000,
  rssBytes: 512 * 1024 * 1024,
  cpus: 1,
  sampleMs: 20,
  output: "build/soak/budget-complete.json",
  command: process.execPath,
  arguments: ["-e", "setTimeout(() => {}, 20)"],
});
assert.equal(completed.status, 0);
assert.equal(completed.report.reason, null);
assert.equal(completed.report.enforcement.detachedDescendants, false);
assert.equal(completed.report.peakProcesses.reduce((sum, process) => sum + process.rssBytes, 0), completed.report.peakRssBytes);
if (process.platform === "linux") {
  assert.equal(completed.report.enforcement.rss, "sampled");
  assert.equal(completed.report.enforcement.processCleanup, "process-group");
  const memory = await processTreeMemory(process.pid);
  assert.ok(memory.processes.some((entry) => entry.pid === process.pid && entry.rssBytes > 0));
  assert.equal(memory.rssBytes, memory.processes.reduce((sum, entry) => sum + entry.rssBytes, 0));

  const leakedProcess = await runBudgeted({
    name: "budget-process-tree",
    wallMs: 2_000,
    rssBytes: 512 * 1024 * 1024,
    cpus: 1,
    sampleMs: 20,
    output: "build/soak/budget-process-tree.json",
    command: process.execPath,
    arguments: [
      "-e",
      "const { spawn } = require('node:child_process'); const fs = require('node:fs'); const child = spawn(process.execPath, ['-e', 'setInterval(() => {}, 30000)'], { stdio: 'ignore' }); fs.writeFileSync('build/soak/budget-process-tree-child.pid', String(child.pid)); child.unref();",
    ],
  });
  assert.equal(leakedProcess.status, 1);
  assert.equal(leakedProcess.report.reason, "process-tree");
  let leakedPid;
  try {
    leakedPid = Number(await readFile("build/soak/budget-process-tree-child.pid", "utf8"));
    assert.throws(() => process.kill(leakedPid, 0), { code: "ESRCH" });
  } finally {
    if (Number.isSafeInteger(leakedPid)) {
      try { process.kill(leakedPid, "SIGKILL"); } catch {}
    }
  }
}

const timedOut = await runBudgeted({
  name: "budget-timeout",
  wallMs: 80,
  rssBytes: 512 * 1024 * 1024,
  cpus: 1,
  sampleMs: 20,
  output: "build/soak/budget-timeout.json",
  command: process.execPath,
  arguments: ["-e", "setTimeout(() => {}, 5000)"],
});
assert.equal(timedOut.status, 1);
assert.equal(timedOut.report.reason, "wall-time");

const shortTimeout = await runBudgeted({
  name: "budget-short-timeout",
  wallMs: 100,
  rssBytes: 512 * 1024 * 1024,
  cpus: 1,
  sampleMs: 1_000,
  output: "build/soak/budget-short-timeout.json",
  command: process.execPath,
  arguments: ["-e", "setTimeout(() => {}, 350)"],
});
assert.equal(shortTimeout.status, 1);
assert.equal(shortTimeout.report.reason, "wall-time");

const longDeadline = await runBudgeted({
  name: "budget-long-deadline",
  wallMs: 2_147_483_648,
  rssBytes: 512 * 1024 * 1024,
  cpus: 1,
  sampleMs: 2_147_483_648,
  output: "build/soak/budget-long-deadline.json",
  command: process.execPath,
  arguments: ["-e", "setTimeout(() => {}, 20)"],
});
assert.equal(longDeadline.status, 0);
assert.equal(longDeadline.report.reason, null);

if (process.platform === "linux") {
  const memoryLimited = await runBudgeted({
    name: "budget-rss",
    wallMs: 2_000,
    rssBytes: 32 * 1024 * 1024,
    cpus: 1,
    sampleMs: 20,
    output: "build/soak/budget-rss.json",
    command: process.execPath,
    arguments: ["-e", "Buffer.alloc(64 * 1024 * 1024, 1); setTimeout(() => {}, 5000)"],
  });
  assert.equal(memoryLimited.status, 1);
  assert.equal(memoryLimited.report.reason, "rss");
}

console.log("resource budget ok");
