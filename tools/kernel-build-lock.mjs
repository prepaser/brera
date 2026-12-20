import { spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { lstat, mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { dirname, join } from "node:path";
import { portableProcessStartTime, processIsRunning, processScope } from "./process-files.mjs";
import { terminateWindowsTree } from "./process-tree.mjs";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const sleep = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));
const processTreeKillGraceMs = 1_000;
const processTreeDrainGraceMs = 5_000;
const releaseMarkerPath = (path) => `${path}.release`;

const releaseMarkerError = (path, cause) => new Error(`build lock release marker requires manual recovery: ${path}`, { cause });

const writeReleaseIntent = async (path, token) => {
  const marker = releaseMarkerPath(path);
  try {
    const existing = await lstat(marker);
    if (!existing.isFile() || existing.isSymbolicLink()) throw releaseMarkerError(path);
    try {
      const metadata = JSON.parse(await readFile(marker, "utf8"));
      if (metadata?.token != null && typeof metadata.token !== "string") throw releaseMarkerError(path);
    } catch (error) {
      if (error?.message?.startsWith("build lock release marker requires manual recovery:")) throw error;
      throw releaseMarkerError(path, error);
    }
  } catch (error) {
    if (error?.code !== "ENOENT") throw error;
  }
  const temporary = `${marker}.${randomUUID()}.tmp`;
  try {
    await writeFile(temporary, `${JSON.stringify({ token, pid: process.pid, releasedAt: Date.now() })}\n`, { flag: "wx", mode: 0o600 });
    await rename(temporary, marker);
  } catch (error) {
    await rm(temporary, { force: true }).catch(() => {});
    throw error;
  }
};

const childExited = (child) => child.exitCode !== null || child.signalCode !== null;

const waitForChildExit = (child, timeoutMs) => new Promise((resolve) => {
  if (childExited(child)) {
    resolve(true);
    return;
  }
  let timer;
  const done = () => {
    if (timer) clearTimeout(timer);
    child.off("close", done);
    child.off("error", done);
    resolve(childExited(child));
  };
  child.once("close", done);
  child.once("error", done);
  timer = setTimeout(() => {
    child.off("close", done);
    child.off("error", done);
    resolve(childExited(child));
  }, timeoutMs);
});

const unixProcessGroupAlive = (pid) => {
  if (!pid) return false;
  try {
    process.kill(-pid, 0);
    return true;
  } catch (error) {
    return error?.code !== "ESRCH";
  }
};

const waitForUnixProcessGroup = async (pid, timeoutMs) => {
  const deadline = Date.now() + timeoutMs;
  while (unixProcessGroupAlive(pid) && Date.now() < deadline) await sleep(25);
  return !unixProcessGroupAlive(pid);
};

const detachChild = (child) => {
  child.unref?.();
  child.stdin?.unref?.();
  child.stdout?.unref?.();
  child.stderr?.unref?.();
};

const terminateChildTree = async (
  child,
  platform = process.platform,
  windowsTerminator = terminateWindowsTree,
  timings = { killGraceMs: processTreeKillGraceMs, drainGraceMs: processTreeDrainGraceMs },
) => {
  if (!child.pid) return;
  if (platform === "win32") {
    let treeTerminated = (await windowsTerminator(child, false)).ok;
    if (!await waitForChildExit(child, timings.killGraceMs)) {
      treeTerminated = (await windowsTerminator(child, true)).ok || treeTerminated;
    }
    if (!await waitForChildExit(child, timings.drainGraceMs)) {
      detachChild(child);
      throw new Error(`build process tree did not drain (pid ${child.pid})`);
    }
    if (!treeTerminated) {
      detachChild(child);
      throw new Error(`build process tree termination could not be verified (pid ${child.pid})`);
    }
    return;
  }
  try { process.kill(-child.pid, "SIGTERM"); } catch {}
  const exited = await waitForChildExit(child, processTreeKillGraceMs);
  const groupGone = await waitForUnixProcessGroup(child.pid, exited ? processTreeKillGraceMs : 0);
  if (!exited || !groupGone) {
    try { process.kill(-child.pid, "SIGKILL"); } catch {}
    const forcedExited = await waitForChildExit(child, processTreeDrainGraceMs);
    const forcedGroupGone = await waitForUnixProcessGroup(child.pid, processTreeDrainGraceMs);
    if (!forcedExited || !forcedGroupGone) {
      detachChild(child);
      throw new Error(`build process tree did not drain (pid ${child.pid})`);
    }
  }
};

const waitForChildTree = async (child, timeoutMs) => {
  if (process.platform === "win32") return waitForChildExit(child, timeoutMs);
  const exited = await waitForChildExit(child, timeoutMs);
  if (!exited) return false;
  return await waitForUnixProcessGroup(child.pid, timeoutMs);
};

const terminateOwnedSupervisedCommand = async (path, token, timeoutMs = processTreeDrainGraceMs) => {
  let owner;
  try {
    owner = JSON.parse(await readFile(path, "utf8"));
  } catch (error) {
    if (error?.code === "ENOENT") return;
    throw error;
  }
  if (owner?.token !== token || owner?.pid !== process.pid) return;
  if (!Number.isSafeInteger(owner.commandPid) || owner.commandPid <= 0) {
    return;
  }
  if (typeof owner.commandStartTime !== "string" || owner.commandStartTime.length === 0) return;
  const commandStartTime = await portableProcessStartTime(owner.commandPid);
  if (commandStartTime == null || commandStartTime !== owner.commandStartTime) return;
  if (process.platform === "win32") {
    try { process.kill(owner.commandPid, "SIGTERM"); } catch {}
    const deadline = Date.now() + timeoutMs;
    while (processIsRunning(owner.commandPid) && Date.now() < deadline) await sleep(25);
    if (processIsRunning(owner.commandPid)) {
      try { process.kill(owner.commandPid, "SIGKILL"); } catch {}
    }
  } else {
    try { process.kill(-owner.commandPid, "SIGTERM"); } catch {}
    if (!await waitForUnixProcessGroup(owner.commandPid, timeoutMs)) {
      try { process.kill(-owner.commandPid, "SIGKILL"); } catch {}
      if (!await waitForUnixProcessGroup(owner.commandPid, timeoutMs)) {
        throw new Error(`supervised build process group did not drain (pid ${owner.commandPid})`);
      }
    }
  }
  try {
    const current = JSON.parse(await readFile(path, "utf8"));
    if (current?.token === token) await rm(path, { force: true });
  } catch (error) {
    if (error?.code !== "ENOENT") throw error;
  }
};

const acquireKernelBuildLock = async (path, options = {}) => {
  const token = options.token ?? randomUUID();
  const go = options.go ?? process.env.BRERA_GO ?? "go";
  const helper = options.helper ?? process.env.BRERA_BUILD_LOCK_HELPER;
  const command = helper ?? go;
  const ownerArgs = ["--lock", path, "--token", token, "--owner-pid", String(process.pid), ...(Number.isFinite(options.unknownOwnerGraceMs) && options.unknownOwnerGraceMs > 0 ? ["--unknown-owner-grace-ms", String(Math.ceil(options.unknownOwnerGraceMs))] : []), ...(options.tryOnly ? ["--try"] : [])];
  const args = helper ? ownerArgs : ["run", "./tools/build-lock", ...ownerArgs];
  const cacheDir = process.env.BRERA_BUILD_LOCK_GOCACHE ?? join(root, "build/.cache/go");
  const tempDir = process.env.BRERA_BUILD_LOCK_GOTMPDIR ?? join(root, "build/.tmp/go");
  await mkdir(cacheDir, { recursive: true });
  await mkdir(tempDir, { recursive: true });
  await mkdir(dirname(path), { recursive: true, mode: 0o700 });
  if (options.signal?.aborted) throw new Error(`build lock acquisition cancelled: ${String(options.signal.reason ?? "abort")}`);
  const env = { ...process.env, GOCACHE: process.env.GOCACHE ?? cacheDir, GOTMPDIR: process.env.GOTMPDIR ?? tempDir, GOWORK: "off" };
  const child = spawn(command, args, { cwd: root, env, stdio: ["pipe", "pipe", "pipe"], windowsHide: true, detached: process.platform !== "win32" });
  const signal = options.signal;
  let output = "";
  let errorOutput = "";
  let settled = false;
  let aborting = false;
  let locked = false;
  let releasing = false;
  let lossError;
  let lossReported = false;
  let abort;
  const reportLoss = (error) => {
    if (!locked || releasing || lossReported) return;
    lossReported = true;
    lossError = error instanceof Error ? error : new Error(String(error));
    try { options.onLoss?.(lossError); } catch {}
  };
  const finish = (resolve, reject, error, value) => {
    if (settled) return;
    settled = true;
    signal?.removeEventListener("abort", abort);
    if (error) reject(error); else resolve(value);
  };
  const promise = new Promise((resolve, reject) => {
    abort = () => {
      if (aborting) return;
      aborting = true;
      void terminateChildTree(child).then(() => {
        finish(resolve, reject, new Error(`build lock acquisition cancelled: ${String(signal.reason ?? "abort")}`));
      }, (error) => {
        finish(resolve, reject, new Error(`build lock acquisition cancellation cleanup failed`, { cause: error }));
      });
    };
    signal?.addEventListener("abort", abort, { once: true });
    child.stdout.setEncoding("utf8");
    child.stderr.setEncoding("utf8");
    child.stdout.on("data", (chunk) => { output += chunk; });
    child.stderr.on("data", (chunk) => { errorOutput += chunk; });
    child.on("error", (error) => {
      if (locked) reportLoss(error);
      else if (!aborting) finish(resolve, reject, error);
    });
    child.on("exit", (code, exitSignal) => {
      if (locked) {
        if (!aborting) reportLoss(new Error(`build lock helper exited during ownership (${exitSignal ?? code})`));
        return;
      }
      if (settled || aborting) return;
      const detail = errorOutput.trim() || output.trim();
      finish(resolve, reject, new Error(`build lock helper exited (${exitSignal ?? code})${detail ? `: ${detail}` : ""}`));
    });
    const ready = () => {
      if (output.includes("busy")) finish(resolve, reject, null, "busy");
      else if (output.includes("locked\n") || output.trim() === "locked") {
        locked = true;
        finish(resolve, reject);
      }
    };
    child.stdout.on("data", ready);
    if (signal?.aborted) abort();
  });
  if (await promise === "busy") return null;
  let released = false;
  const marker = releaseMarkerPath(path);
  const assertOwned = () => {
    if (lossError) throw lossError;
  };
  const release = async () => {
    if (released) return;
    released = true;
    releasing = true;
    let ownershipError;
    let ownerTokenMatches = false;
    let markerError;
    try {
      await writeReleaseIntent(path, token);
    } catch (error) {
      markerError = error;
    }
    try {
      const entry = await lstat(path);
      if (entry.isDirectory() || entry.isSymbolicLink()) {
        ownershipError = Object.assign(new Error(`build lock metadata is not a regular file: ${path}`), { code: entry.isDirectory() ? "EISDIR" : "ELOOP" });
      }
      if (!ownershipError) {
        const metadata = JSON.parse(await readFile(path, "utf8"));
        ownerTokenMatches = metadata?.token === token;
        if (!ownerTokenMatches) ownershipError = new Error(`build lock ownership changed: ${path}`);
      }
    } catch (error) {
      if (error?.code !== "ENOENT") ownershipError = error instanceof SyntaxError
        ? new Error(`build lock metadata requires manual recovery: ${path}`, { cause: error })
        : error;
    }
    child.stdin.end();
    if (!await waitForChildTree(child, options.releaseTimeoutMs ?? 2_000)) await terminateChildTree(child);
    if (!ownershipError && !markerError && ownerTokenMatches && childExited(child)) {
      try {
        const metadata = JSON.parse(await readFile(path, "utf8"));
        if (metadata?.token === token) await rm(path, { force: true });
      } catch (error) {
        if (error?.code !== "ENOENT") ownershipError = error;
      }
    }
    if (!ownershipError && !markerError && ownerTokenMatches && childExited(child)) await rm(marker, { force: true });
    if (!ownershipError && markerError) ownershipError = markerError;
    if (ownershipError) throw ownershipError;
    if (lossError) throw lossError;
  };
  release.assertOwned = assertOwned;
  release.signal = signal;
  return release;
};

const runKernelBuildCommand = async (path, command, args = [], options = {}) => {
  const token = options.token ?? randomUUID();
  const go = options.go ?? process.env.BRERA_GO ?? "go";
  const helper = options.helper ?? process.env.BRERA_BUILD_LOCK_HELPER;
  const ownerArgs = ["--lock", path, "--token", token, "--owner-pid", String(process.pid), "--run", "--", command, ...args];
  const signal = options.signal;
  if (signal?.aborted) throw new Error(`supervised build cancelled: ${String(signal.reason ?? "abort")}`);
  const cacheDir = process.env.BRERA_BUILD_LOCK_GOCACHE ?? join(root, "build/.cache/go");
  const tempDir = process.env.BRERA_BUILD_LOCK_GOTMPDIR ?? join(root, "build/.tmp/go");
  await mkdir(cacheDir, { recursive: true });
  await mkdir(tempDir, { recursive: true });
  await mkdir(dirname(path), { recursive: true, mode: 0o700 });
  if (signal?.aborted) throw new Error(`supervised build cancelled: ${String(signal.reason ?? "abort")}`);
  const child = spawn(helper ?? go, helper ? ownerArgs : ["run", "./tools/build-lock", ...ownerArgs], {
    cwd: root,
    env: { ...process.env, GOCACHE: process.env.GOCACHE ?? cacheDir, GOTMPDIR: process.env.GOTMPDIR ?? tempDir, GOWORK: "off", BRERA_BUILD_LOCK_HELD: "1", BRERA_BUILD_LOCK_TOKEN: token, BRERA_BUILD_LOCK_PATH: path },
    stdio: "inherit",
    windowsHide: true,
    detached: process.platform !== "win32",
  });
  let termination;
  let abortResolve;
  const aborted = new Promise((resolve) => { abortResolve = resolve; });
  const stop = () => {
    termination ??= terminateChildTree(child);
    termination.then(
      () => abortResolve({ type: "cancelled" }),
      (error) => abortResolve({ type: "termination-error", error }),
    );
  };
  signal?.addEventListener("abort", stop, { once: true });
  if (signal?.aborted) stop();
  const childResult = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("exit", (exitCode, signalName) => resolve([exitCode, signalName]));
  });
  let result;
  try {
    result = await Promise.race([childResult, aborted]);
  } finally {
    signal?.removeEventListener("abort", stop);
  }
  if (Array.isArray(result)) {
    try {
      await lstat(path);
      await writeReleaseIntent(path, token);
    } catch (error) {
      if (error?.code !== "ENOENT") throw error;
    }
    await terminateOwnedSupervisedCommand(path, token);
  }
  if (!Array.isArray(result)) {
    if (result.type === "termination-error") throw result.error;
    return 1;
  }
  const [code, exitSignal] = result;
  if (termination) await termination;
  if (signal?.aborted) return 1;
  if (exitSignal) return 1;
  return code ?? 1;
};

const ownsKernelBuildLock = async (path, token = process.env.BRERA_BUILD_LOCK_TOKEN) => {
  if (!token) return false;
  try {
    const owner = JSON.parse(await readFile(path, "utf8"));
    if (owner?.token !== token || !Number.isSafeInteger(owner.pid) || owner.pid <= 0) return false;
    if (!processIsRunning(owner.pid)) return false;
    if (!Number.isSafeInteger(owner.helperPid) || owner.helperPid <= 0) return false;
    if (!processIsRunning(owner.helperPid)) return false;
    const helperStartTime = await portableProcessStartTime(owner.helperPid);
    if (typeof owner.helperStartTime === "string" && owner.helperStartTime.length > 0
      && (helperStartTime == null || helperStartTime !== owner.helperStartTime)) return false;
    const scope = await processScope();
    if (typeof owner.scope === "string" && owner.scope.length > 0 && typeof scope === "string" && scope.length > 0 && owner.scope !== scope) return false;
    const actualStartTime = await portableProcessStartTime(owner.pid);
    if (actualStartTime == null) return owner.startTime == null || (typeof owner.startTime === "string" && owner.startTime.length > 0);
    return typeof owner.startTime === "string"
      && owner.startTime.length > 0
      && typeof actualStartTime === "string"
      && actualStartTime.length > 0
      && owner.startTime === actualStartTime;
  } catch {
    return false;
  }
};

export { acquireKernelBuildLock, ownsKernelBuildLock, runKernelBuildCommand, terminateChildTree };
