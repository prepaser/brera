import { execFile } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import { realpathSync, statSync } from "node:fs";
import {
  copyFile,
  lstat,
  mkdir,
  mkdtemp,
  readFile,
  readdir,
  realpath,
  rename,
  rm,
  utimes,
  writeFile,
} from "node:fs/promises";
import { basename, dirname, isAbsolute, join, relative, resolve, sep } from "node:path";
import { homedir } from "node:os";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { promisify } from "node:util";
import { durableRename, ownerStatus, portableProcessStartTime as processStartTime, processIsRunning, processScope, syncDirectory, syncFile } from "./process-files.mjs";
import { acquireKernelBuildLock, ownsKernelBuildLock, runKernelBuildCommand } from "./kernel-build-lock.mjs";
import { terminateWindowsTree } from "./process-tree.mjs";

const execFileAsync = promisify(execFile);
const execOutputLimit = 16 * 1024 * 1024;
async function terminateRuntimeCommand(child) {
  if (!child.pid || child.exitCode != null || child.signalCode != null) return;
  if (process.platform === "win32") {
    const result = await terminateWindowsTree(child, true);
    if (!result.ok) throw result.error;
    return;
  }
  const tracked = new Map();
  const freeze = async (pid, parent) => {
    const start = await processStartTime(pid);
    if (!start) throw new Error(`cannot verify build process ${pid}`);
    if (parent !== undefined) {
      const { stdout } = await execFileAsync("ps", ["-o", "ppid=", "-p", String(pid)], { timeout: 2_000 });
      if (Number(stdout.trim()) !== parent) throw new Error(`build process changed parent: ${pid}`);
    }
    process.kill(pid, "SIGSTOP");
    tracked.set(pid, start);
    const stopped = await processStartTime(pid);
    if (stopped !== start) {
      const { stdout } = await execFileAsync("ps", ["-o", "ppid=,stat=", "-p", String(pid)], { timeout: 2_000 }).catch(() => ({ stdout: "" }));
      const status = /^\s*(\d+)\s+(\S+)/u.exec(stdout);
      const verifiedReplacement = stopped && await processStartTime(pid) === stopped;
      const unverifiedChild = !stopped && Number(status?.[1]) === (parent ?? process.pid);
      if (status && /^[Tt]/u.test(status[2]) && (verifiedReplacement || unverifiedChild)) {
        try { process.kill(pid, "SIGCONT"); } catch {}
      }
      throw new Error(`build process changed: ${pid}`);
    }
  };
  const signalTracked = async (pid, signal) => {
    const start = await processStartTime(pid);
    if (!start && processIsRunning(pid)) throw new Error(`cannot verify build process ${pid}`);
    if (start !== tracked.get(pid)) return;
    try { process.kill(pid, signal); } catch (error) { if (error?.code !== "ESRCH") throw error; }
  };
  const liveTracked = async () => {
    const { stdout } = await execFileAsync("ps", ["-axo", "pid=,stat="], { maxBuffer: execOutputLimit, timeout: 2_000 });
    const live = [];
    for (const line of stdout.split("\n")) {
      const match = /^\s*(\d+)\s+(\S+)/u.exec(line);
      if (!match || match[2].startsWith("Z")) continue;
      const pid = Number(match[1]);
      if (!tracked.has(pid)) continue;
      const start = await processStartTime(pid);
      if (!start) throw new Error(`cannot verify build process ${pid}`);
      if (start === tracked.get(pid)) live.push(pid);
    }
    return live;
  };
  try {
    await freeze(child.pid);
    let stable = false;
    for (let round = 0; round < 64; round += 1) {
      const { stdout } = await execFileAsync("ps", ["-axo", "pid=,ppid=,stat="], { maxBuffer: execOutputLimit, timeout: 2_000 });
      let added = false;
      for (const line of stdout.split("\n")) {
        const match = /^\s*(\d+)\s+(\d+)\s+(\S+)/u.exec(line);
        if (!match || match[3].startsWith("Z")) continue;
        const pid = Number(match[1]);
        if (!tracked.has(pid) && tracked.has(Number(match[2]))) {
          await freeze(pid, Number(match[2]));
          added = true;
        }
      }
      if (!added) { stable = true; break; }
    }
    if (!stable) throw new Error("build process tree did not stabilize");
    const pids = [...tracked.keys()].reverse();
    for (const pid of pids) await signalTracked(pid, "SIGKILL");
    const forcedDeadline = Date.now() + 5_000;
    let live = await liveTracked();
    while (live.length && Date.now() < forcedDeadline) {
      await new Promise((resolvePromise) => setTimeout(resolvePromise, 25));
      live = await liveTracked();
    }
    if (live.length) throw new Error(`build processes did not drain: ${live.join(", ")}`);
  } catch (error) {
    for (const pid of [...tracked.keys()].reverse()) {
      try { await signalTracked(pid, "SIGKILL"); } catch {}
    }
    throw error;
  }
}
const exec = async (command, args, options = {}) => {
  const { signal, ...settings } = options;
  if (!signal) return execFileAsync(command, args, { maxBuffer: execOutputLimit, ...settings });
  signal.throwIfAborted();
  let child;
  let termination;
  let finishCancellation;
  const cancellation = new Promise((resolvePromise) => { finishCancellation = resolvePromise; });
  const work = new Promise((resolvePromise, reject) => {
    child = execFile(command, args, { maxBuffer: execOutputLimit, ...settings }, (error, stdout, stderr) => {
      if (error) reject(error);
      else resolvePromise({ stdout, stderr });
    });
  });
  const stop = () => {
    if (termination) return;
    termination = terminateRuntimeCommand(child).then(() => null, (error) => error);
    void termination.then(() => finishCancellation({ cancelled: true }));
  };
  signal.addEventListener("abort", stop, { once: true });
  if (signal.aborted) stop();
  const completed = work.then((result) => ({ result }), (error) => ({ failure: error }));
  const outcome = await Promise.race([completed, cancellation]);
  signal.removeEventListener("abort", stop);
  if (termination) {
    const error = await termination;
    if (error) {
      error.runtimeProcessTreeUndrained = true;
      throw error;
    }
    if (outcome.cancelled) {
      let timer;
      const drained = await Promise.race([
        completed.then(() => true),
        new Promise((resolvePromise) => { timer = setTimeout(() => resolvePromise(false), 5_000); }),
      ]);
      clearTimeout(timer);
      if (!drained) {
        const error = new Error(`runtime command did not drain (pid ${child.pid})`);
        error.runtimeProcessTreeUndrained = true;
        throw error;
      }
    }
  }
  signal.throwIfAborted();
  if (outcome.failure) throw outcome.failure;
  return outcome.result;
};
const root = fileURLToPath(new URL("../", import.meta.url));
const buildDir = join(root, "build/runtime");
const runtimeCargoTarget = (rootDir, environment = process.env) => resolve(rootDir, environment.CARGO_TARGET_DIR || "target");
const runtimeCargoEnvironment = (environment, targetDir) => ({ ...environment, CARGO_TARGET_DIR: targetDir });
const runtimeWasmCargoConfiguration = (environment, targetDir, sysroot, rootDir = root) => {
  const cargoHome = resolve(rootDir, environment.CARGO_HOME || join(environment.HOME || environment.USERPROFILE || homedir(), ".cargo"));
  const paths = new Map();
  for (const [path, prefix] of [[rootDir, "/brera"], [cargoHome, "/cargo"], [targetDir, "/brera-target"], [sysroot, "/rust"]]) {
    const absolute = resolve(rootDir, path);
    paths.set(absolute, prefix);
    try { paths.set(realpathSync(absolute), prefix); } catch {}
  }
  // rustc uses the last matching prefix.
  const flags = [...paths].sort(([a], [b]) => a.length - b.length)
    .map(([path, prefix]) => `--remap-path-prefix=${path}=${prefix}`);
  const env = runtimeCargoEnvironment(environment, targetDir);
  if (environment.CARGO_ENCODED_RUSTFLAGS !== undefined || environment.RUSTFLAGS !== undefined) {
    const previous = environment.CARGO_ENCODED_RUSTFLAGS !== undefined
      ? environment.CARGO_ENCODED_RUSTFLAGS.split("\x1f").filter(Boolean)
      : environment.RUSTFLAGS.trim().split(/\s+/u).filter(Boolean);
    env.CARGO_ENCODED_RUSTFLAGS = [...previous, ...flags].join("\x1f");
    return { env, args: [] };
  }
  return { env, args: ["--config", `target.wasm32-unknown-unknown.rustflags=${JSON.stringify(flags)}`] };
};
const lockPath = join(buildDir, ".build-lock");
const lockLeaseMs = 15 * 60 * 1000;
const lockMalformedGraceMs = 1_000;
const runtimeArtifacts = ["brera_wasm.opt.wasm", "wasm-opt-cache.json", "worker.js", "ui.js", "wasm"];
const transactionName = ".runtime-publish-transaction.json";
const runtimeStagingOwnerName = ".runtime-staging-owner.json";
const runtimeUndrainedMarkerName = ".runtime-undrained.json";
const isReleaseBuild = (value) => value === "1";
const runtimeWasmOptFlags = (environment = process.env) => {
  const wasmOptLevel = environment.BRERA_WASM_OPT_LEVEL ?? "-O3";
  if (!["-Oz", "-O2", "-O3"].includes(wasmOptLevel)) {
    throw new Error("BRERA_WASM_OPT_LEVEL must be -Oz, -O2, or -O3");
  }
  return [
    "--enable-bulk-memory",
    "--enable-nontrapping-float-to-int",
    wasmOptLevel,
  ];
};

const runtimeBuildConfiguration = (options = {}) => {
  const environment = { ...(options.environment ?? process.env) };
  const releaseBuild = options.releaseBuild ?? isReleaseBuild(environment.BRERA_RELEASE);
  const cargoTargetDir = environment.CARGO_TARGET_DIR
    ? join(runtimeCargoTarget(root, environment), "brera-worktrees", createHash("sha256").update(root).digest("hex").slice(0, 24))
    : runtimeCargoTarget(root, environment);
  return {
    environment,
    releaseBuild,
    cargoTargetDir,
    releaseWasm: join(cargoTargetDir, "wasm32-unknown-unknown/release/brera_wasm.wasm"),
    wasmOptFlags: runtimeWasmOptFlags(environment),
  };
};

const hash = (value) => createHash("sha256").update(value).digest("hex");
const optimizationCacheInput = (releaseBytes, packageBytes, executableBytes, flags) => hash(Buffer.concat([
  Buffer.from("brera-optimization-v2\0"),
  releaseBytes,
  Buffer.from("\0package\0"),
  packageBytes,
  Buffer.from("\0executable\0"),
  executableBytes,
  Buffer.from(`\0flags\0${flags.join("\0")}`),
]));
const sleep = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));
const readOptional = async (path) => {
  try {
    return await readFile(path);
  } catch (error) {
    if (error?.code === "ENOENT") return null;
    throw error;
  }
};

function validRuntimeBuildLockOwner(owner) {
  return Number.isSafeInteger(owner?.pid) && owner.pid > 0
    && (owner.startTime == null || typeof owner.startTime === "string")
    && (owner.scope == null || typeof owner.scope === "string")
    && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/iu.test(owner?.token ?? "")
    && Number.isFinite(owner?.createdAt);
}

async function cleanupRotatedRuntimeBuildLocks(runtimeDir = buildDir, options = {}) {
  const isRunning = options.processIsRunning ?? processIsRunning;
  const getStartTime = options.processStartTime ?? processStartTime;
  const getScope = options.processScope ?? processScope;
  const currentScope = await getScope();
  const leaseMs = options.lockLeaseMs ?? lockLeaseMs;
  for (const name of await readdir(runtimeDir)) {
    if (!/^\.build-lock\.stale-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/iu.test(name)) continue;
    const path = join(runtimeDir, name);
    const entry = await lstat(path).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (!entry) continue;
    if (!entry.isFile() || entry.isSymbolicLink()) continue;
    let owner;
    try {
      owner = JSON.parse(await readFile(path, "utf8"));
    } catch {
      continue;
    }
    if (!validRuntimeBuildLockOwner(owner)) continue;
    const actualStartTime = await getStartTime(owner.pid);
    const status = ownerStatus(owner, { actualStartTime, running: isRunning(owner.pid), ageMs: Date.now() - entry.mtimeMs, leaseMs, currentScope });
    if (status === "alive" || status === "unknown") continue;
    await rm(path, { force: true });
  }
}

async function acquireRuntimeBuildLock(options = {}) {
  await mkdir(buildDir, { recursive: true });
  return await acquireKernelBuildLock(lockPath, options);
}

async function refreshRuntimeBuildLock(token) {
  try {
    const owner = JSON.parse(await readFile(lockPath, "utf8"));
    if (owner?.token === token) await utimes(lockPath, new Date(), new Date());
  } catch {}
}

async function withRuntimeBuildLock(action) {
  const controller = new AbortController();
  await validateInheritedGenericBuildLock();
  const claimed = inheritedRuntimeBuildLockClaimed();
  const inherited = await ownsInheritedRuntimeBuildLock();
  if (claimed && !inherited) throw new Error(`runtime build lock ownership lost: ${lockPath}`);
  let monitor;
  if (inherited) {
    const token = inheritedRuntimeBuildLockToken();
    monitor = setInterval(() => {
      void ownsKernelBuildLock(lockPath, token).then((owned) => {
        if (!owned) controller.abort(new Error(`runtime build lock ownership lost: ${lockPath}`));
      });
    }, 100);
    monitor.unref?.();
    try {
      return await action(controller.signal);
    } finally {
      clearInterval(monitor);
    }
  }
  const release = await acquireRuntimeBuildLock({ signal: controller.signal, onLoss: (error) => controller.abort(error) });
  try {
    const delay = Number(process.env.BRERA_RUNTIME_BUILD_DELAY_MS ?? "0");
    if (Number.isSafeInteger(delay) && delay > 0 && delay <= 60_000) await sleep(delay);
    return await action(controller.signal);
  } finally {
    await release();
  }
}

async function validateInheritedGenericBuildLock(environment = process.env) {
  if (environment.BRERA_BUILD_LOCK_HELD !== "1") return;
  const inheritedPath = environment.BRERA_BUILD_LOCK_PATH;
  const token = environment.BRERA_BUILD_LOCK_TOKEN;
  const owned = inheritedPath && token
    && await ownsKernelBuildLock(resolve(root, inheritedPath), token);
  if (!owned) throw new Error(`build lock ownership lost: ${inheritedPath || "<unset>"}`);
}

async function ownsInheritedRuntimeBuildLock() {
  const token = inheritedRuntimeBuildLockToken();
  if (!token) return false;
  try {
    const owner = JSON.parse(await readFile(lockPath, "utf8"));
    if (owner?.token !== token || !processIsRunning(owner.pid)) return false;
    if (Number.isSafeInteger(owner.helperPid) && owner.helperPid > 0) {
      if (!processIsRunning(owner.helperPid)) return false;
      const helperStartTime = await processStartTime(owner.helperPid);
      if (typeof owner.helperStartTime === "string" && owner.helperStartTime.length > 0
        && (helperStartTime == null || helperStartTime !== owner.helperStartTime)) return false;
    }
    const scope = await processScope();
    if (typeof owner.scope === "string" && typeof scope === "string" && owner.scope !== scope) return false;
    const actualStartTime = await processStartTime(owner.pid);
    if (actualStartTime == null) return owner.startTime == null || (typeof owner.startTime === "string" && owner.startTime.length > 0);
    return typeof owner.startTime === "string"
      && owner.startTime.length > 0
      && typeof actualStartTime === "string"
      && actualStartTime.length > 0
      && owner.startTime === actualStartTime;
  } catch {
    return false;
  }
}

function inheritedRuntimeBuildLockToken(environment = process.env) {
  if (environment.BRERA_BUILD_LOCK_HELD === "1") {
    const inheritedPath = environment.BRERA_BUILD_LOCK_PATH;
    if (inheritedPath && sameRuntimeBuildLockPath(inheritedPath)) {
      return environment.BRERA_BUILD_LOCK_TOKEN || null;
    }
  }
  if (environment.BRERA_RUNTIME_BUILD_LOCK_HELD === "1") {
    return environment.BRERA_RUNTIME_BUILD_LOCK_TOKEN || null;
  }
  return null;
}

function inheritedRuntimeBuildLockClaimed(environment = process.env) {
  if (environment.BRERA_BUILD_LOCK_HELD !== "1") return false;
  const inheritedPath = environment.BRERA_BUILD_LOCK_PATH;
  return Boolean(inheritedPath && sameRuntimeBuildLockPath(inheritedPath));
}

function canonicalPath(path) {
  const resolved = resolve(root, path);
  let current = resolved;
  const suffix = [];
  while (true) {
    try {
      return join(realpathSync.native(current), ...suffix.reverse());
    } catch (error) {
      const parent = dirname(current);
      if (parent === current) return resolved;
      suffix.push(basename(current));
      current = parent;
    }
  }
}

function sameRuntimeBuildLockPath(path) {
  if (canonicalPath(path) === canonicalPath(lockPath)) return true;
  try {
    const left = statSync(resolve(root, path), { bigint: true });
    const right = statSync(lockPath, { bigint: true });
    return left.ino > 0n
      && left.dev === right.dev
      && left.ino === right.ino;
  } catch (error) {
    if (["ENOENT", "ENOTDIR"].includes(error?.code)) return false;
    throw error;
  }
}

const exists = async (path) => await lstat(path).then(() => true, (error) => {
  if (error?.code === "ENOENT") return false;
  throw error;
});

function validRuntimeStagingOwner(owner) {
  return Number.isSafeInteger(owner?.pid) && owner.pid > 0
    && (owner.startTime == null || typeof owner.startTime === "string")
    && (owner.scope == null || typeof owner.scope === "string")
    && /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/iu.test(owner?.token ?? "")
    && Number.isFinite(owner?.createdAt);
}

async function cleanupRuntimeStaging(runtimeParent = dirname(buildDir), options = {}) {
  const isRunning = options.processIsRunning ?? processIsRunning;
  const getStartTime = options.processStartTime ?? processStartTime;
  const getScope = options.processScope ?? processScope;
  const currentScope = await getScope();
  const leaseMs = options.lockLeaseMs ?? lockLeaseMs;
  for (const name of await readdir(runtimeParent)) {
    if (!name.startsWith(".runtime-staging-")) continue;
    const staging = join(runtimeParent, name);
    const stagingEntry = await lstat(staging).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (!stagingEntry || !stagingEntry.isDirectory() || stagingEntry.isSymbolicLink()) continue;
    if (await lstat(join(staging, runtimeUndrainedMarkerName)).then(() => true, (error) => error?.code === "ENOENT" ? false : Promise.reject(error))) continue;
    const ownerPath = join(staging, runtimeStagingOwnerName);
    const ownerEntry = await lstat(ownerPath).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    let owner = null;
    if (ownerEntry?.isFile() && !ownerEntry.isSymbolicLink()) {
      try {
        owner = JSON.parse(await readFile(ownerPath, "utf8"));
      } catch {}
    }
    const age = Date.now() - (ownerEntry?.mtimeMs ?? stagingEntry.mtimeMs);
    if (!validRuntimeStagingOwner(owner)) {
      if (age < leaseMs) continue;
      await rm(staging, { recursive: true, force: true });
      continue;
    }
    const actualStartTime = await getStartTime(owner.pid);
    const status = ownerStatus(owner, { actualStartTime, running: isRunning(owner.pid), ageMs: age, leaseMs, currentScope });
    if (status === "alive" || status === "unknown") continue;
    await rm(staging, { recursive: true, force: true });
  }
}

async function createRuntimeStagingOwner(staging) {
  const token = randomUUID();
  const ownerPath = join(staging, runtimeStagingOwnerName);
  await writeFile(ownerPath, `${JSON.stringify({ pid: process.pid, startTime: await processStartTime(process.pid), scope: await processScope(), token, createdAt: Date.now() })}\n`, { flag: "wx" });
  await syncFile(ownerPath);
  const heartbeat = setInterval(() => void refreshRuntimeStagingOwner(ownerPath, token), Math.max(1_000, Math.floor(lockLeaseMs / 3)));
  heartbeat.unref?.();
  return async () => {
    clearInterval(heartbeat);
    await rm(ownerPath, { force: true });
  };
}

async function refreshRuntimeStagingOwner(ownerPath, token) {
  try {
    const owner = JSON.parse(await readFile(ownerPath, "utf8"));
    if (owner?.token === token) await utimes(ownerPath, new Date(), new Date());
  } catch {}
}

async function syncTree(path, sync = syncFile, syncParent = syncDirectory) {
  const entry = await lstat(path);
  if (!entry.isDirectory()) {
    await sync(path);
    return;
  }
  for (const name of await readdir(path)) await syncTree(join(path, name), sync, syncParent);
  await syncParent(path);
}

async function runtimeArtifactDigest(path) {
  const entry = await lstat(path);
  if (!entry.isDirectory()) return hash(Buffer.concat([Buffer.from("file\0"), await readFile(path)]));
  const digest = createHash("sha256").update("directory\0");
  for (const name of (await readdir(path)).sort()) {
    digest.update(name).update("\0").update(await runtimeArtifactDigest(join(path, name))).update("\0");
  }
  return digest.digest("hex");
}

async function assertRuntimeBackup(name, path) {
  const expectedDirectory = name === "wasm";
  const visit = async (current, root = false) => {
    const entry = await lstat(current);
    if (entry.isSymbolicLink()) throw new Error(`runtime publication backup requires manual recovery: ${name}`);
    if (root && entry.isDirectory() !== expectedDirectory) throw new Error(`runtime publication backup requires manual recovery: ${name}`);
    if (!entry.isDirectory()) {
      if (!entry.isFile()) throw new Error(`runtime publication backup requires manual recovery: ${name}`);
      return;
    }
    for (const child of await readdir(current)) await visit(join(current, child));
  };
  await visit(path, true);
}

async function writeRuntimeTransaction(runtimeDir, state, sync = syncFile, syncParent = syncDirectory) {
  const journal = join(runtimeDir, transactionName);
  const temporary = join(runtimeDir, `.runtime-publish-${randomUUID()}.tmp`);
  await writeFile(temporary, `${JSON.stringify(state)}\n`);
  await sync(temporary);
  await durableRename(temporary, journal, rename, syncParent);
}

function transactionEntries(runtimeDir, state) {
  const phases = ["publishing", "committed", "rollingBack"];
  if (state?.version !== 1 || !/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/u.test(state.id) || !phases.includes(state.phase) || !Array.isArray(state.entries)) {
    throw new Error("invalid runtime publication transaction");
  }
  if (state.entries.length !== runtimeArtifacts.length) throw new Error("invalid runtime publication entries");
  let incomplete = false;
  const entries = state.entries.map((entry, index) => {
    const name = runtimeArtifacts[index];
    const flags = [entry?.backupPending, entry?.backedUp, entry?.publishing, entry?.published];
    if (entry?.name !== name || !/^[0-9a-f]{64}$/u.test(entry.digest) || flags.some((flag) => typeof flag !== "boolean")) {
      throw new Error("invalid runtime publication entry");
    }
    if (!["pending", "prepared", "complete"].includes(entry.rollback)
      || (entry.originalDigest !== null && !/^[0-9a-f]{64}$/u.test(entry.originalDigest))
      || (entry.rollback === "prepared" && entry.backedUp && entry.originalDigest === null)) {
      throw new Error("invalid runtime publication rollback entry");
    }
    if ((entry.backupPending && (entry.publishing || entry.published)) || (entry.publishing && entry.published)) {
      throw new Error("invalid runtime publication transition");
    }
    if (entry.published) {
      if (incomplete) throw new Error("invalid runtime publication order");
    } else {
      incomplete = true;
      if (index > 0 && state.entries[index - 1]?.published !== true && flags.some(Boolean)) {
        throw new Error("invalid runtime publication order");
      }
    }
    const destination = join(runtimeDir, name);
    const backup = `${destination}.previous-${state.id}`;
    if (dirname(destination) !== runtimeDir || dirname(backup) !== runtimeDir) throw new Error("runtime publication path escapes output directory");
    return { entry, destination, backup };
  });
  if (state.phase === "committed" && entries.some(({ entry }) => !entry.published || entry.backupPending || entry.publishing)) {
    throw new Error("invalid committed runtime publication");
  }
  return entries;
}

async function rollbackRuntimeTransaction(runtimeDir, state, renameFile = rename, syncParent = syncDirectory, signal, sync = syncFile) {
  const assertOwned = () => {
    if (signal?.aborted) throw signal.reason instanceof Error ? signal.reason : new Error(String(signal.reason ?? "runtime build lock ownership lost"));
  };
  const entries = transactionEntries(runtimeDir, state);
  if (state.phase !== "rollingBack") {
    state.phase = "rollingBack";
    assertOwned();
    await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
  }
  const plans = [];
  for (const { entry, destination, backup } of entries) {
    assertOwned();
    const destinationExists = await exists(destination);
    const backupExists = await exists(backup);
    if (backupExists) await assertRuntimeBackup(entry.name, backup);
    if (destinationExists) await assertRuntimeBackup(entry.name, destination);
    const originalExists = entry.originalDigest !== null;
    const touched = entry.backupPending || entry.backedUp || entry.publishing || entry.published || entry.rollback !== "pending";
    if (entry.rollback === "complete" || !touched) {
      if (backupExists || (originalExists
        ? !destinationExists || await runtimeArtifactDigest(destination) !== entry.originalDigest
        : destinationExists)) throw new Error(`runtime publication rollback conflict: ${entry.name}`);
      plans.push({ type: "complete", entry, destination, backup });
      continue;
    }
    if (originalExists) {
      if (!backupExists) {
        if (!destinationExists) {
          throw new Error(`runtime publication missing required backup requires manual recovery: ${entry.name}`);
        }
        if (await runtimeArtifactDigest(destination) !== entry.originalDigest) {
          throw new Error(`runtime publication rollback conflict: ${entry.name}`);
        }
        plans.push({ type: "complete", entry, destination, backup });
        continue;
      }
      const originalDigest = await runtimeArtifactDigest(backup);
      if (entry.originalDigest !== originalDigest) {
        throw new Error(`runtime publication rollback conflict: ${entry.name}`);
      }
      if (destinationExists && await runtimeArtifactDigest(destination) !== entry.digest) {
        throw new Error(`runtime publication conflict: ${entry.name}`);
      }
      plans.push({ type: "restore", entry, destination, backup });
      continue;
    }
    if (backupExists) {
      throw new Error(`runtime publication rollback conflict: ${entry.name}`);
    }
    if (destinationExists) {
      if (await runtimeArtifactDigest(destination) !== entry.digest) {
        throw new Error(`runtime publication conflict: ${entry.name}`);
      }
      plans.push({ type: "remove", entry, destination, backup });
    } else {
      plans.push({ type: "complete", entry, destination, backup });
    }
  }
  for (const plan of plans.reverse()) {
    assertOwned();
    const { entry, destination, backup } = plan;
    if (plan.type === "complete") {
      entry.rollback = "complete";
      await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
      continue;
    }
    entry.rollback = "prepared";
    await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
    if (await exists(destination)) {
      if (await runtimeArtifactDigest(destination) !== entry.digest) {
        throw new Error(`runtime publication conflict: ${entry.name}`);
      }
      await rm(destination, { recursive: true, force: true });
      await syncParent(dirname(destination));
    }
    if (plan.type === "restore") {
      if (!(await exists(backup))) {
        throw new Error(`runtime publication missing required backup requires manual recovery: ${entry.name}`);
      }
      await durableRename(backup, destination, renameFile, syncParent);
      if (!entry.originalDigest || await runtimeArtifactDigest(destination) !== entry.originalDigest) {
        throw new Error(`runtime publication rollback conflict: ${entry.name}`);
      }
    }
    entry.rollback = "complete";
    await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
  }
  assertOwned();
  await rm(join(runtimeDir, transactionName), { force: true });
  await syncParent(runtimeDir);
}

async function recoverOrphanedRuntimeBackups(runtimeDir, renameFile = rename, syncParent = syncDirectory, signal) {
  const names = await readdir(runtimeDir);
  const plans = [];
  const generations = new Set();
  for (const artifact of runtimeArtifacts) {
    const backups = names.filter((name) => name.startsWith(`${artifact}.previous-`));
    const prefix = `${artifact}.previous-`;
    const invalid = backups.filter((name) => !/^[0-9a-f]{8}-[0-9a-f]{4}-[1-5][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/iu.test(name.slice(prefix.length)));
    if (invalid.length > 0) throw new Error(`unowned runtime publication backup requires manual recovery: ${invalid.join(", ")}`);
    const destination = join(runtimeDir, artifact);
    if (backups.length > 1) throw new Error(`multiple runtime publication backups require manual recovery: ${artifact}`);
    if (backups.length === 0) continue;
    await assertRuntimeBackup(artifact, join(runtimeDir, backups[0]));
    generations.add(backups[0].slice(prefix.length).toLowerCase());
    plans.push({ backup: join(runtimeDir, backups[0]), destination, restore: !(await exists(destination)) });
  }
  if (generations.size > 1) {
    throw new Error("multiple runtime publication generations require manual recovery");
  }
  for (const { backup, destination, restore } of plans) {
    if (signal?.aborted) throw signal.reason instanceof Error ? signal.reason : new Error(String(signal.reason ?? "runtime build lock ownership lost"));
    if (restore) await durableRename(backup, destination, renameFile, syncParent);
    else throw new Error(`orphaned runtime publication backup conflicts with existing output: ${destination}`);
  }
}

async function recoverRuntimePublication(runtimeDir = buildDir, options = {}) {
  const assertOwned = () => {
    if (options.signal?.aborted) throw options.signal.reason instanceof Error
      ? options.signal.reason
      : new Error(String(options.signal.reason ?? "runtime build lock ownership lost"));
  };
  assertOwned();
  await mkdir(runtimeDir, { recursive: true });
  const renameFile = options.renameFile ?? rename;
  const syncParent = options.syncDirectory ?? syncDirectory;
  const journal = join(runtimeDir, transactionName);
  if (await exists(journal)) {
    let state;
    try {
      state = JSON.parse(await readFile(journal, "utf8"));
      transactionEntries(runtimeDir, state);
    } catch (error) {
      throw new Error(`invalid runtime publication journal requires manual recovery: ${journal}`, { cause: error });
    }
    if (state.phase === "committed") {
      const entries = transactionEntries(runtimeDir, state);
      const mismatched = [];
      for (const { entry, destination } of entries) {
        if (await exists(destination)) await assertRuntimeBackup(entry.name, destination);
        if (!(await exists(destination)) || await runtimeArtifactDigest(destination) !== entry.digest) mismatched.push(entry.name);
      }
      for (const { entry, backup } of entries) if (await exists(backup)) await assertRuntimeBackup(entry.name, backup);
      if (mismatched.length === 0) {
        for (const { backup } of entries) {
          assertOwned();
          await rm(backup, { recursive: true, force: true });
        }
        assertOwned();
        await rm(journal, { force: true });
        await syncParent(runtimeDir);
      } else {
        await rollbackRuntimeTransaction(runtimeDir, state, renameFile, syncParent, options.signal);
      }
    } else {
      await rollbackRuntimeTransaction(runtimeDir, state, renameFile, syncParent, options.signal);
    }
  }
  assertOwned();
  await recoverOrphanedRuntimeBackups(runtimeDir, renameFile, syncParent, options.signal);
  assertOwned();
  await cleanupRuntimeStaging(dirname(runtimeDir), options);
  for (const name of await readdir(runtimeDir)) {
    if (name.startsWith(".runtime-publish-") && name.endsWith(".tmp")) {
      assertOwned();
      await rm(join(runtimeDir, name), { force: true });
    }
  }
}

async function publishRuntimeGeneration(runtimeDir, staging, options = {}) {
  const renameFile = options.renameFile ?? rename;
  const sync = options.syncFile ?? syncFile;
  const syncParent = options.syncDirectory ?? syncDirectory;
  const assertOwned = () => {
    if (options.signal?.aborted) throw options.signal.reason instanceof Error
      ? options.signal.reason
      : new Error(String(options.signal.reason ?? "runtime build lock ownership lost"));
  };
  assertOwned();
  for (const name of runtimeArtifacts) await syncTree(join(staging, name), sync, syncParent);
  const state = {
    version: 1,
    id: randomUUID(),
    phase: "publishing",
    entries: await Promise.all(runtimeArtifacts.map(async (name) => {
      const destination = join(runtimeDir, name);
      const originalExists = await exists(destination);
      return {
        name,
        digest: await runtimeArtifactDigest(join(staging, name)),
        backupPending: false,
        backedUp: false,
        publishing: false,
        published: false,
        rollback: "pending",
        originalDigest: originalExists ? await runtimeArtifactDigest(destination) : null,
      };
    })),
  };
  assertOwned();
  await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
  try {
    for (const { entry, destination, backup } of transactionEntries(runtimeDir, state)) {
      entry.backupPending = true;
      assertOwned();
      await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
      if (await exists(destination)) {
        assertOwned();
        await durableRename(destination, backup, renameFile, syncParent);
        entry.backedUp = true;
      }
      entry.backupPending = false;
      assertOwned();
      await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
      entry.publishing = true;
      assertOwned();
      await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
      assertOwned();
      await durableRename(join(staging, entry.name), destination, renameFile, syncParent);
      entry.publishing = false;
      entry.published = true;
      assertOwned();
      await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
    }
    state.phase = "committed";
    assertOwned();
    await writeRuntimeTransaction(runtimeDir, state, sync, syncParent);
  } catch (error) {
    await rollbackRuntimeTransaction(runtimeDir, state, renameFile, syncParent, options.signal, sync);
    throw error;
  }
  for (const { backup } of transactionEntries(runtimeDir, state)) {
    assertOwned();
    await rm(backup, { recursive: true, force: true });
  }
  assertOwned();
  await rm(join(runtimeDir, transactionName), { force: true });
  assertOwned();
  await syncParent(runtimeDir);
}

async function buildRuntime(options = {}) {
  const { environment, releaseBuild, cargoTargetDir, releaseWasm, wasmOptFlags } = runtimeBuildConfiguration(options);
  await mkdir(buildDir, { recursive: true });
  await recoverRuntimePublication(buildDir, { signal: options.signal });
  const staging = await mkdtemp(join(dirname(buildDir), ".runtime-staging-"));
  const stagedWasmDir = join(staging, "wasm");
  const stagedOptimizedWasm = join(staging, "brera_wasm.opt.wasm");
  const stagedOptimizationCache = join(staging, "wasm-opt-cache.json");
  let releaseStagingOwner = async () => {};
  let undrained = false;
  try {
    releaseStagingOwner = await createRuntimeStagingOwner(staging);
    const rustc = environment.RUSTC || environment.CARGO_BUILD_RUSTC || "rustc";
    const { stdout } = await exec(rustc, ["--print", "sysroot"], { cwd: root, env: environment, signal: options.signal });
    const wasmCargo = runtimeWasmCargoConfiguration(environment, cargoTargetDir, stdout.trimEnd());
    await exec("cargo", ["build", "-p", "brera-wasm", "--release", "--target", "wasm32-unknown-unknown",
      ...(environment.BRERA_VM_JIT === "1" ? ["--features", "vm-jit"] : []),
      ...(environment.BRERA_VM_PROFILE === "1" ? ["--features", "vm-profile"] : []),
      "--config", "profile.release.package.brera-core.opt-level=3", ...wasmCargo.args], {
      cwd: root,
      env: { ...wasmCargo.env, CARGO_BUILD_JOBS: environment.CARGO_BUILD_JOBS ?? "2" },
      signal: options.signal,
    });
    options.signal?.throwIfAborted();
    const [releaseBytes, binaryenPackage, cachedOutput, cachedMetadata] = await Promise.all([
      readFile(releaseWasm),
      readFile(join(root, "node_modules/binaryen/package.json")),
      readOptional(join(buildDir, "brera_wasm.opt.wasm")),
      readOptional(join(buildDir, "wasm-opt-cache.json")),
    ]);
    const binaryen = JSON.parse(binaryenPackage.toString("utf8"));
    const binaryenRoot = join(root, "node_modules/binaryen");
    const executableEntry = binaryen?.bin?.["wasm-opt"];
    if (typeof executableEntry !== "string") throw new Error("binaryen package does not declare wasm-opt");
    const wasmOptExecutable = resolve(binaryenRoot, executableEntry);
    const executableRelative = relative(binaryenRoot, wasmOptExecutable);
    if (isAbsolute(executableRelative) || executableRelative === ".." || executableRelative.startsWith(`..${sep}`)) {
      throw new Error("binaryen wasm-opt executable escapes its package");
    }
    const wasmOptBytes = await readFile(wasmOptExecutable);
    const optimizationInput = optimizationCacheInput(releaseBytes, binaryenPackage, wasmOptBytes, wasmOptFlags);
    let cache = null;
    try {
      cache = cachedMetadata ? JSON.parse(cachedMetadata.toString("utf8")) : null;
    } catch {}
    if (cachedOutput && cache?.input === optimizationInput && cache?.output === hash(cachedOutput)) {
      await copyFile(join(buildDir, "brera_wasm.opt.wasm"), stagedOptimizedWasm);
    } else {
      const stagedReleaseWasm = join(staging, "release.wasm");
      await writeFile(stagedReleaseWasm, releaseBytes);
      await exec(process.execPath, [wasmOptExecutable, ...wasmOptFlags, stagedReleaseWasm, "-o", stagedOptimizedWasm], { cwd: root, signal: options.signal });
    }
    const optimized = await readFile(stagedOptimizedWasm);
    await writeFile(stagedOptimizationCache, `${JSON.stringify({ input: optimizationInput, output: hash(optimized) })}\n`);
    await exec("cargo", ["run", "-q", "-p", "brera-build", "--", stagedOptimizedWasm, stagedWasmDir], {
      cwd: root,
      env: runtimeCargoEnvironment(environment, cargoTargetDir),
      signal: options.signal,
    });
    options.signal?.throwIfAborted();

    const wasm = await readFile(join(stagedWasmDir, "brera_wasm.wasm"));
    const coreHash = hash(wasm);
    const wasmPlugin = {
      name: "brera-wasm",
      setup(api) {
        api.onResolve({ filter: /^@brera\/wasm$/ }, () => ({ path: join(stagedWasmDir, "brera_wasm.js") }));
      },
    };
    const bundleOptions = {
      bundle: true,
      format: "iife",
      platform: "browser",
      target: "es2023",
      sourcemap: releaseBuild ? false : "inline",
      minify: releaseBuild,
    };
    await build({
      ...bundleOptions,
      entryPoints: [join(root, "web/runtime/worker.ts")],
      outfile: join(staging, "worker.js"),
      define: { __BRERA_CORE_HASH__: JSON.stringify(coreHash) },
      plugins: [wasmPlugin],
    });
    options.signal?.throwIfAborted();
    await build({
      ...bundleOptions,
      entryPoints: [join(root, "web/runtime/index.ts")],
      outfile: join(staging, "ui.js"),
      define: { __BRERA_CORE_HASH__: JSON.stringify(coreHash) },
    });
    options.signal?.throwIfAborted();

    await publishRuntimeGeneration(buildDir, staging, { signal: options.signal });
  } catch (error) {
    undrained = error?.runtimeProcessTreeUndrained === true;
    throw error;
  } finally {
    if (undrained) await writeFile(join(staging, runtimeUndrainedMarkerName), "manual cleanup required\n");
    await releaseStagingOwner();
    if (!undrained) await rm(staging, { recursive: true, force: true });
  }
}

async function isRuntimeBuildMain(modulePath = fileURLToPath(import.meta.url), entryPath = process.argv[1]) {
  if (!entryPath) return false;
  try {
    return await realpath(modulePath) === await realpath(entryPath);
  } catch (error) {
    if (error?.code === "ENOENT") return false;
    throw error;
  }
}

if (await isRuntimeBuildMain()) {
  const args = process.argv.slice(2);
  if (args.some((argument) => argument !== "--recover-only")) {
    throw new Error("usage: node tools/build-runtime.mjs [--recover-only]");
  }
  await validateInheritedGenericBuildLock();
  const claimed = inheritedRuntimeBuildLockClaimed();
  const inherited = claimed && inheritedRuntimeBuildLockToken() != null;
  if (claimed && (!inherited || !await ownsInheritedRuntimeBuildLock())) {
    throw new Error(`runtime build lock ownership lost: ${lockPath}`);
  }
  if (!inherited) {
    process.exitCode = await runKernelBuildCommand(lockPath, process.execPath, [fileURLToPath(import.meta.url), ...args]);
  } else {
    await withRuntimeBuildLock(async (signal) => {
      if (args.includes("--recover-only")) await recoverRuntimePublication(buildDir, { signal });
      else await buildRuntime({ signal });
    });
  }
}

export {
  acquireRuntimeBuildLock,
  buildRuntime,
  cleanupRotatedRuntimeBuildLocks,
  inheritedRuntimeBuildLockClaimed,
  inheritedRuntimeBuildLockToken,
  validateInheritedGenericBuildLock,
  isReleaseBuild,
  isRuntimeBuildMain,
  optimizationCacheInput,
  publishRuntimeGeneration,
  recoverRuntimePublication,
  runtimeCargoEnvironment,
  runtimeWasmCargoConfiguration,
  runtimeCargoTarget,
  runtimeArtifactDigest,
  runtimeArtifacts,
  runtimeBuildConfiguration,
  runtimeWasmOptFlags,
  exec as execRuntimeCommand,
  terminateRuntimeCommand,
  withRuntimeBuildLock,
};
