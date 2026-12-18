import assert from "node:assert/strict";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { readFile, readdir, rm } from "node:fs/promises";
import { delimiter, join, resolve } from "node:path";
import { EventEmitter } from "node:events";
import { spawn } from "node:child_process";
import { chmod, mkdir } from "node:fs/promises";

import { runFuzzSuite } from "../../tools/run-fuzz-suite.mjs";
import { makeWorkspaceTemp } from "../lib/workspace-temp.mjs";

const directory = await makeWorkspaceTemp("brera-fuzz-suite-");
const ambient = join(directory, "ordinary-target");
mkdirSync(ambient);
const ordinary = join(ambient, "ordinary-artifact");
writeFileSync(ordinary, "keep");
try {
  for (const failure of [null, "status", "spawn"]) {
    const calls = [];
    let drains = 0;
    let target;
    const run = () => runFuzzSuite({
      environment: { CARGO_TARGET_DIR: ambient, KEEP: "present" },
      temporaryRoot: directory,
      async terminate() { drains += 1; },
      spawn(command, args, options) {
        target ??= options.env.CARGO_TARGET_DIR;
        calls.push(args[3]);
        assert.equal(command, "cargo");
        assert.notEqual(target, ambient);
        assert.equal(options.env.CARGO_TARGET_DIR, target);
        assert.equal(options.env.KEEP, "present");
        assert.deepEqual(args.slice(0, 3), ["+nightly", "fuzz", "run"]);
        assert.equal(args[args.indexOf("--target-dir") + 1], target);
        assert.deepEqual(args.slice(args.indexOf("--") + 1), ["-max_total_time=10", "-timeout=5"]);
        assert.ok(existsSync(target));
        writeFileSync(join(target, "fuzz-artifact"), "temporary");
        const child = new EventEmitter();
        queueMicrotask(() => {
          if (failure === "spawn") child.emit("error", new Error("spawn failed"));
          else child.emit("exit", failure === "status" ? 7 : 0, null);
        });
        return child;
      },
    });
    if (failure) await assert.rejects(run, failure === "status" ? /compiler exited with 7/ : /spawn failed/);
    else await run();
    assert.deepEqual(calls, failure ? ["compiler"] : ["compiler", "project_loader", "save_decoders", "worker_protocol"]);
    assert.equal(drains, calls.length);
    assert.equal(existsSync(target), false, "owned fuzz artifacts survived suite completion");
    assert.equal(readFileSync(ordinary, "utf8"), "keep", "suite cleaned an ordinary build target");
  }
  const controller = new AbortController();
  const duringDrain = new AbortController();
  let releaseDrain;
  let beginDrain;
  const draining = new Promise((resolve) => { beginDrain = resolve; });
  const pendingDrain = runFuzzSuite({
    temporaryRoot: directory,
    signal: duringDrain.signal,
    spawn() {
      const child = new EventEmitter();
      queueMicrotask(() => child.emit("exit", 0, null));
      return child;
    },
    async terminate() {
      beginDrain();
      await new Promise((resolve) => { releaseDrain = resolve; });
    },
  });
  await draining;
  duringDrain.abort(new Error("cancelled during drain"));
  releaseDrain();
  await assert.rejects(pendingDrain, /cancelled during drain/);
  const pending = runFuzzSuite({
    temporaryRoot: directory,
    signal: controller.signal,
    spawn() { return new EventEmitter(); },
    async terminate() { throw new Error("could not drain"); },
  });
  controller.abort(new Error("cancelled"));
  await assert.rejects(pending, /temporary target retained/);
  assert.equal((await readdir(directory)).filter((name) => name.startsWith("brera-fuzz-target-")).length, 1);
  if (process.platform !== "win32") {
    const successGroups = [];
    const successMarkers = [];
    let successTarget;
    const successSource = `const { spawn } = require("node:child_process"); const fs = require("node:fs"); const child = spawn(process.execPath, ["-e", "setTimeout(() => {}, 30000)"], { stdio: "ignore" }); child.unref(); fs.writeFileSync(process.argv[1], String(child.pid)); process.exit(0);`;
    try {
      await runFuzzSuite({
        temporaryRoot: directory,
        spawn(_command, args, options) {
          successTarget = options.env.CARGO_TARGET_DIR;
          const marker = join(directory, `success-${args[3]}.pid`);
          successMarkers.push(marker);
          const child = spawn(process.execPath, ["-e", successSource, marker], { ...options, stdio: "ignore" });
          successGroups.push(child.pid);
          return child;
        },
      }).catch((error) => {
        assert.match(error.message, /temporary target retained/);
        assert.ok(existsSync(successTarget));
      });
      for (const marker of successMarkers) {
        const pid = Number(readFileSync(marker, "utf8"));
        const status = await readFile(`/proc/${pid}/stat`, "utf8").catch(() => "");
        assert.ok(!status || status.slice(status.lastIndexOf(") ") + 2).startsWith("Z ") || existsSync(successTarget));
      }
    } finally {
      for (const group of successGroups) if (group) try { process.kill(-group, "SIGKILL"); } catch {}
    }
    let failedGroup;
    let failedTarget;
    const failedMarker = join(directory, "failed-child.pid");
    const failedSource = `const { spawn } = require("node:child_process"); const fs = require("node:fs"); const child = spawn(process.execPath, ["-e", "setTimeout(() => {}, 30000)"], { stdio: "ignore" }); child.unref(); fs.writeFileSync(process.argv[1], String(child.pid)); process.exit(1);`;
    try {
      await assert.rejects(runFuzzSuite({
        temporaryRoot: directory,
        spawn(_command, _args, options) {
          failedTarget = options.env.CARGO_TARGET_DIR;
          const child = spawn(process.execPath, ["-e", failedSource, failedMarker], { ...options, stdio: "ignore" });
          failedGroup = child.pid;
          return child;
        },
      }), /compiler exited with 1|temporary target retained/);
      const pid = Number(readFileSync(failedMarker, "utf8"));
      const status = await readFile(`/proc/${pid}/stat`, "utf8").catch(() => "");
      assert.ok(!status || status.slice(status.lastIndexOf(") ") + 2).startsWith("Z ") || existsSync(failedTarget));
    } finally {
      if (failedGroup) try { process.kill(-failedGroup, "SIGKILL"); } catch {}
    }
    const bin = join(directory, "bin");
    const temporary = join(directory, "interrupt-targets");
    const marker = join(directory, "cargo.pid");
    await mkdir(bin);
    await mkdir(temporary);
    writeFileSync(join(bin, "cargo"), '#!/bin/sh\nprintf "%s" "$$" > "$BRERA_FUZZ_TEST_MARKER"\nsleep 30\n');
    await chmod(join(bin, "cargo"), 0o755);
    const runner = spawn(process.execPath, [resolve("tools/run-fuzz-suite.mjs")], {
      detached: true,
      stdio: "ignore",
      env: { ...process.env, PATH: `${bin}${delimiter}${process.env.PATH ?? ""}`, TMPDIR: temporary, BRERA_FUZZ_TEST_MARKER: marker },
    });
    const exit = new Promise((resolveExit) => runner.once("exit", (code, signal) => resolveExit({ code, signal })));
    let cargoPid;
    let finished = false;
    try {
      for (let attempt = 0; attempt < 200 && !existsSync(marker); attempt += 1) await new Promise((resolveWait) => setTimeout(resolveWait, 25));
      assert.ok(existsSync(marker), "fake cargo did not start");
      cargoPid = Number(readFileSync(marker, "utf8"));
      runner.kill("SIGINT");
      let timer;
      try {
        const result = await Promise.race([exit, new Promise((_, reject) => { timer = setTimeout(() => reject(new Error("fuzz interrupt timed out")), 10_000); })]);
        assert.deepEqual(result, { code: 130, signal: null });
      } finally { clearTimeout(timer); }
      assert.deepEqual(await readdir(temporary), []);
      finished = true;
    } finally {
      if (runner.exitCode === null && runner.signalCode === null) try { process.kill(-runner.pid, "SIGKILL"); } catch {}
      if (!finished && Number.isSafeInteger(cargoPid) && cargoPid > 1) try { process.kill(-cargoPid, "SIGKILL"); } catch {}
    }
  }
} finally {
  await rm(directory, { recursive: true, force: true });
}
console.log("fuzz suite isolation ok");
