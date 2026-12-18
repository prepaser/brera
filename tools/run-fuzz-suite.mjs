import { spawn as spawnProcess } from "node:child_process";
import { randomUUID } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { terminateChildTree } from "./kernel-build-lock.mjs";

const targets = ["compiler", "project_loader", "save_decoders", "worker_protocol"];

class FuzzInterrupted extends Error {
  constructor(signal) {
    super(`fuzz suite interrupted by ${signal}`);
    this.signal = signal;
  }
}

export async function runFuzzSuite({ environment = process.env, spawn = spawnProcess, terminate = terminateChildTree, temporaryRoot = tmpdir(), signal } = {}) {
  const directory = mkdtempSync(join(temporaryRoot, "brera-fuzz-target-"));
  const env = {
    ...environment,
    CARGO_TARGET_DIR: directory,
    CARGO_BUILD_JOBS: environment.CARGO_BUILD_JOBS ?? "2",
    ASAN_OPTIONS: "detect_odr_violation=0:detect_leaks=0",
  };
  const interrupted = new AbortController();
  const onInterrupt = () => interrupted.abort(new FuzzInterrupted("SIGINT"));
  const onTerminate = () => interrupted.abort(new FuzzInterrupted("SIGTERM"));
  process.on("SIGINT", onInterrupt);
  process.on("SIGTERM", onTerminate);
  const abort = signal ? AbortSignal.any([signal, interrupted.signal]) : interrupted.signal;
  let failure;
  let drained = true;
  try {
    for (const target of targets) {
      abort.throwIfAborted();
      const args = [
        "+nightly", "fuzz", "run", target, "--target-dir", directory,
        "--", "-max_total_time=10", "-timeout=5",
      ];
      const supervised = process.platform === "win32" && spawn === spawnProcess;
      const command = supervised ? "go" : "cargo";
      const commandArgs = supervised
        ? ["run", "./tools/build-lock", "--lock", join(directory, "supervisor.lock"), "--token", randomUUID(), "--owner-pid", String(process.pid), "--run", "--", "cargo", ...args]
        : args;
      const child = spawn(command, commandArgs, { stdio: "inherit", env, detached: process.platform !== "win32" });
      let termination;
      let finishCancellation;
      const cancellation = new Promise((resolve) => { finishCancellation = resolve; });
      const stop = () => {
        if (termination) return;
        termination = terminate(child).then(() => null, (error) => error);
        void termination.then(() => finishCancellation({ cancelled: true }));
      };
      abort.addEventListener("abort", stop, { once: true });
      if (abort.aborted) stop();
      const exit = new Promise((resolve) => {
        child.once("error", (error) => resolve({ error }));
        child.once("exit", (status, exitSignal) => resolve({ status, signal: exitSignal }));
      });
      const result = await Promise.race([exit, cancellation]);
      abort.removeEventListener("abort", stop);
      if (termination) {
        const error = await termination;
        if (error) { drained = false; throw error; }
      }
      abort.throwIfAborted();
      if (!termination && !(supervised && !result.error && result.status === 0)) {
        try { await terminate(child); } catch (error) { drained = false; throw error; }
      }
      abort.throwIfAborted();
      if (result.error || result.status !== 0) {
        if (result.error) throw result.error;
        throw new Error(`${target} exited with ${result.signal ?? result.status}`);
      }
    }
  } catch (error) {
    failure = error;
  } finally {
    process.off("SIGINT", onInterrupt);
    process.off("SIGTERM", onTerminate);
    if (drained) {
      try { rmSync(directory, { recursive: true, force: true }); } catch (error) { failure ??= error; }
    } else {
      failure = new Error(`fuzz build process did not drain; temporary target retained at ${directory}`, { cause: failure });
    }
  }
  if (failure) throw failure;
}

if (fileURLToPath(import.meta.url) === resolve(process.argv[1] ?? "")) {
  try {
    await runFuzzSuite();
  } catch (error) {
    if (!(error instanceof FuzzInterrupted)) throw error;
    console.error(error.message);
    process.exitCode = error.signal === "SIGINT" ? 130 : 143;
  }
}
