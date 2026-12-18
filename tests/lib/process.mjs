import { spawn } from "node:child_process";
import { terminateWindowsTree } from "../../tools/process-tree.mjs";

const DEFAULT_MAX_OUTPUT_BYTES = 1 << 20;

export async function runCommand(command, args = [], options = {}) {
  const result = await runProcess(command, args, {
    ...options,
    capture: false,
  });
  if (result.signal !== null || result.code !== 0) {
    throw processExitError(command, args, result);
  }
  return result;
}

export function runCaptured(command, args = [], options = {}) {
  return runProcess(command, args, {
    ...options,
    capture: true,
  });
}

async function runProcess(command, args, options) {
  const capture = options.capture === true;
  const maxOutputBytes = options.maxOutputBytes ?? DEFAULT_MAX_OUTPUT_BYTES;
  const timeoutMs = options.timeoutMs;
  if (!Number.isSafeInteger(maxOutputBytes) || maxOutputBytes < 0) {
    throw new RangeError("maxOutputBytes must be a non-negative safe integer");
  }
  if (timeoutMs !== undefined && (!Number.isSafeInteger(timeoutMs) || timeoutMs <= 0)) {
    throw new RangeError("timeoutMs must be a positive safe integer");
  }
  const stdio = capture ? ["ignore", "pipe", "pipe"] : options.stdio ?? "inherit";
  return new Promise((resolve, reject) => {
    let spawnError = null;
    let outputError = null;
    let timeoutError = null;
    let forceKillTimer = null;
    let drainTimer = null;
    let timeoutTimer = null;
    let closed = false;
    let closeResult = null;
    let settling = false;
    let settled = false;
    let killRequested = false;
    let cleanupError = null;
    let cleanupDone = Promise.resolve();
    let child;
    try {
      child = spawn(command, args, {
        cwd: options.cwd,
        env: options.env,
        stdio,
        detached: (capture || timeoutMs !== undefined) && process.platform !== "win32",
      });
    } catch (error) {
      reject(error);
      return;
    }

    const signalTree = (signal) => {
      if ((capture || timeoutMs !== undefined) && process.platform === "win32" && child.pid) {
        cleanupDone = cleanupDone.then(async () => {
          const result = await terminateWindowsTree(child, true);
          if (!result.ok) cleanupError ??= result.error;
        });
        return;
      }
      if ((capture || timeoutMs !== undefined) && process.platform !== "win32" && child.pid) {
        try {
          process.kill(-child.pid, signal);
          return;
        } catch {}
      }
      if (child.exitCode === null && child.signalCode === null) child.kill(signal);
    };
    const kill = () => {
      if (killRequested) return;
      killRequested = true;
      if (process.platform === "win32") signalTree("SIGKILL");
      else signalTree("SIGTERM");
      if (forceKillTimer === null) {
        forceKillTimer = setTimeout(() => {
          if (process.platform !== "win32") signalTree("SIGKILL");
          forceKillTimer = null;
          if (closeResult !== null) {
            maybeSettle(closeResult);
          } else {
            drainTimer = setTimeout(() => {
              closeResult = {
                code: child.exitCode,
                signal: child.signalCode,
                stdout: stdout?.value() ?? "",
                stderr: stderr?.value() ?? "",
              };
              cleanupError ??= new Error("process tree did not close after termination");
              child.stdout?.destroy();
              child.stderr?.destroy();
              child.unref();
              maybeSettle(closeResult);
            }, 5_000);
            drainTimer.unref?.();
          }
        }, 250);
      }
    };
    const stdout = capture
      ? boundedOutput(child.stdout, "stdout", maxOutputBytes, (error) => {
          outputError ??= error;
        }, kill)
      : null;
    const stderr = capture
      ? boundedOutput(child.stderr, "stderr", maxOutputBytes, (error) => {
          outputError ??= error;
        }, kill)
      : null;
    child.once("error", (error) => {
      spawnError = error;
    });
    child.once("close", (code, signal) => {
      closed = true;
      if (timeoutTimer !== null) clearTimeout(timeoutTimer);
      closeResult = {
        code,
        signal,
        stdout: stdout?.value() ?? "",
        stderr: stderr?.value() ?? "",
      };
      if (forceKillTimer === null) maybeSettle(closeResult);
    });
    const maybeSettle = (result) => {
      if (settled || settling) return;
      settling = true;
      cleanupDone.then(() => {
        if (cleanupError) {
          result.processTreeDrained = false;
          result.cleanupError = cleanupError.message;
        }
        settle(result);
      }, () => {
        result.processTreeDrained = false;
        result.cleanupError = cleanupError?.message ?? "process tree cleanup failed";
        settle(result);
      });
    };
    const settle = (result) => {
      if (settled) return;
      settled = true;
      if (forceKillTimer !== null) clearTimeout(forceKillTimer);
      if (drainTimer !== null) clearTimeout(drainTimer);
      if (timeoutTimer !== null) clearTimeout(timeoutTimer);
      if (spawnError) {
        reject(spawnError);
      } else if (outputError) {
        outputError.result = result;
        reject(outputError);
      } else if (timeoutError) {
        timeoutError.result = result;
        reject(timeoutError);
      } else {
        resolve(result);
      }
    };
    if (timeoutMs !== undefined) {
      timeoutTimer = setTimeout(() => {
        if (closed) return;
        timeoutError = new Error(`${command} ${args.join(" ")} exceeded ${timeoutMs} ms`);
        timeoutError.name = "ProcessTimeoutError";
        kill();
      }, timeoutMs);
    }
  });
}

function boundedOutput(stream, name, maxBytes, onLimit, kill) {
  let bytes = 0;
  const chunks = [];
  let limited = false;
  const collector = {
    value: () => Buffer.concat(chunks).toString("utf8"),
  };
  stream.on("data", (chunk) => {
    if (limited) return;
    const buffer = Buffer.isBuffer(chunk) ? chunk : Buffer.from(String(chunk));
    const size = buffer.byteLength;
    if (bytes + size > maxBytes) {
      const remaining = Math.max(0, maxBytes - bytes);
      if (remaining > 0) chunks.push(buffer.subarray(0, remaining));
      bytes = maxBytes;
      const error = new Error(`${name} exceeded ${maxBytes} byte output limit`);
      error.name = "ProcessOutputLimitError";
      limited = true;
      onLimit(error);
      kill();
      return;
    }
    bytes += size;
    chunks.push(buffer);
  });
  return collector;
}

function processExitError(command, args, result) {
  const error = new Error(
    `${command} ${args.join(" ")} exited with ${result.signal ?? result.code}`,
  );
  error.name = "ProcessExitError";
  error.result = result;
  return error;
}
