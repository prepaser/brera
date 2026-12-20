import { spawn } from "node:child_process";
import { createHash, randomUUID } from "node:crypto";
import {
  chmod,
  cp,
  copyFile,
  lstat,
  mkdir,
  mkdtemp,
  open,
  readFile,
  readlink,
  readdir,
  realpath,
  rename,
  rm,
  rmdir,
  stat,
  writeFile,
} from "node:fs/promises";
import { basename, dirname, join, parse, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { portableProcessStartTime as processStartTime, processIsRunning, syncDirectory, syncFile } from "./process-files.mjs";
import { acquireKernelBuildLock, ownsKernelBuildLock, runKernelBuildCommand } from "./kernel-build-lock.mjs";
import { terminateWindowsTree } from "./process-tree.mjs";

const root = fileURLToPath(new URL("../", import.meta.url));
const targets = [
  ["linux", "amd64"],
  ["linux", "arm64"],
  ["windows", "amd64"],
  ["windows", "arm64"],
  ["darwin", "amd64"],
  ["darwin", "arm64"],
];

const cancellation = (signal) => new Error(
  signal instanceof Error
    ? `desktop build cancelled: ${signal.message}`
    : `desktop build cancelled by ${signal ?? "signal"}`,
  signal instanceof Error ? { cause: signal } : undefined,
);
const lockMalformedGraceMs = 1000;
const defaultLockLeaseMs = 15 * 60 * 1000;
const defaultUnknownOwnerGraceMs = defaultLockLeaseMs;
const processTreeKillGraceMs = 1_000;
const processTreeDrainGraceMs = processTreeKillGraceMs * 5;
const undrainedStagingMarker = ".desktop-undrained.json";
const terminationTimeout = (operation, milliseconds, message) => new Promise((resolve) => {
  let settled = false;
  const timer = setTimeout(() => {
    if (settled) return;
    settled = true;
    resolve({ ok: false, error: new Error(message) });
  }, milliseconds);
  operation.then((result) => {
    if (settled) return;
    settled = true;
    clearTimeout(timer);
    resolve(result);
  }, (error) => {
    if (settled) return;
    settled = true;
    clearTimeout(timer);
    resolve({ ok: false, error });
  });
});

// Node has no dirfd-relative, O_NOFOLLOW mutations. Keep build/publication
// roots owned and non-symlinked; every operation revalidates its path. Windows
// ACLs cannot be inspected portably, so its final ACL boundary is external.
const unsafeDirectory = (path, reason) => new Error(`unsafe desktop build directory ${path}: ${reason}`);

const run = (command, args, env = process.env, abortSignal, cwd = root) =>
  new Promise((resolve, reject) => {
    if (abortSignal?.aborted) {
      reject(cancellation(abortSignal.reason));
      return;
    }
    const child = spawn(command, args, { cwd, env, stdio: "inherit", detached: process.platform !== "win32" });
    let stopped = false;
    let exited = false;
    let settled = false;
    let forceTimer = null;
    let drainTimer = null;
    let drainDeadline = 0;
    let terminationFinished = false;
    let forceFinished = false;
    let terminationFailure = null;
    let terminationTreeUnknown = false;
    const settle = (error) => {
      if (settled) return;
      settled = true;
      if (forceTimer) clearTimeout(forceTimer);
      if (drainTimer) clearTimeout(drainTimer);
      abortSignal?.removeEventListener("abort", stop);
      if (error) reject(error);
      else resolve();
    };
    const groupAlive = () => {
      if (process.platform === "win32" || !child.pid) return false;
      try {
        process.kill(-child.pid, 0);
        return true;
      } catch (error) {
        return error?.code !== "ESRCH";
      }
    };
    const terminateTree = (force) => {
      if (!child.pid) return Promise.resolve({ ok: true });
      if (process.platform !== "win32") {
        try {
          process.kill(-child.pid, force ? "SIGKILL" : "SIGTERM");
        } catch {}
        return Promise.resolve({ ok: true });
      }
      return terminateWindowsTree(child, force);
    };
    const finishStopped = () => {
      if (!stopped || !terminationFinished) return;
      if (exited && !groupAlive()) {
        const error = terminationFailure ?? cancellation(abortSignal?.reason);
        if (terminationTreeUnknown) {
          error.desktopProcessTreeUndrained = true;
          error.desktopProcessPid = child.pid ?? null;
          if (!error.message.includes("process tree")) error.message = `${error.message}; process tree termination could not be verified (pid ${child.pid ?? "unknown"})`;
        }
        settle(error);
        return;
      }
      if (!forceFinished) return;
      if (Date.now() >= drainDeadline) {
        const error = terminationFailure ?? new Error("desktop build cancellation could not drain the process tree");
        error.desktopProcessTreeUndrained = true;
        error.desktopProcessPid = child.pid ?? null;
        if (!error.message.includes("process tree")) error.message = `${error.message}; process tree did not drain (pid ${child.pid ?? "unknown"})`;
        settle(error);
        return;
      }
      if (!drainTimer) {
        drainTimer = setTimeout(() => {
          drainTimer = null;
          finishStopped();
        }, 25);
      }
    };
    const stop = () => {
      if (stopped) return;
      stopped = true;
      void terminateTree(false).then((result) => {
        terminationFinished = true;
        if (!result.ok) {
          terminationFailure = result.error;
          terminationTreeUnknown = result.treeUnknown === true;
        }
        finishStopped();
      }).catch((error) => {
        terminationFinished = true;
        terminationFailure = error;
        terminationTreeUnknown = true;
        finishStopped();
      });
      forceTimer = setTimeout(() => {
        void terminationTimeout(
          terminateTree(true),
          processTreeDrainGraceMs,
          "desktop build cancellation force termination timed out",
        ).then((result) => {
          if (!result.ok) {
            terminationFailure ??= result.error;
            terminationTreeUnknown ||= result.treeUnknown === true;
          }
          terminationFinished = true;
          forceFinished = true;
          drainDeadline = Date.now() + processTreeDrainGraceMs;
          finishStopped();
        }).catch((error) => {
          terminationFailure ??= error;
          terminationTreeUnknown = true;
          terminationFinished = true;
          forceFinished = true;
          drainDeadline = Date.now() + processTreeDrainGraceMs;
          finishStopped();
        });
      }, processTreeKillGraceMs);
    };
    abortSignal?.addEventListener("abort", stop, { once: true });
    if (abortSignal?.aborted) stop();
    child.on("error", (error) => settle(error));
    child.on("exit", (code, exitSignal) => {
      exited = true;
      if (stopped) {
        finishStopped();
        return;
      }
      if (code === 0) return settle();
      settle(new Error(`${command} ${args.join(" ")} failed (${exitSignal ?? code})`));
    });
  });

const hostTarget = () => {
  const goos = { darwin: "darwin", linux: "linux", win32: "windows" }[process.platform];
  const goarch = { arm64: "arm64", x64: "amd64" }[process.arch];
  if (!goos || !goarch) throw new Error(`unsupported host target: ${process.platform}/${process.arch}`);
  return [goos, goarch];
};

const parseArgs = (kind, args) => {
  if (args.includes("--help") || args.includes("-h")) {
    process.stdout.write(`usage: node tools/build-${kind}.mjs [--all]\n`);
    process.exit(0);
  }
  if (args.length === 0) return false;
  if (args.length === 1 && args[0] === "--all") return true;
  throw new Error(`usage: node tools/build-${kind}.mjs [--all]`);
};

const config = (kind) => {
  if (kind === "player") {
    const buildDir = resolve(root, process.env.BRERA_PLAYER_BUILD_DIR ?? "build");
    const outputDir = resolve(root, process.env.BRERA_PLAYER_OUTPUT_DIR ?? join(buildDir, "player"));
    return {
      allName: "brera-player",
      binary: "brera-player",
      buildDir,
      outputDir,
      publicationLockDir: join(root, "build", "locks"),
      sourceMain: join(root, "cmd", "brera-player", "main.go"),
      embeddedHTML: "brera-player.html",
      outputHTML: resolve(root, process.env.BRERA_PLAYER_HTML ?? join(outputDir, "brera-player.html")),
      stagedHTML: "brera-player.html",
      staging: ".player-staging-",
      lock: "player",
      tag: "brera_player",
      generatorArgs: ["-launcher", "-minify"],
    };
  }
  if (kind === "app") {
    const buildDir = resolve(root, process.env.BRERA_APP_BUILD_DIR ?? "build");
    return {
      allName: "brera",
      binary: "brera",
      buildDir,
      outputDir: resolve(root, process.env.BRERA_APP_OUTPUT_DIR ?? join(buildDir, "app")),
      publicationLockDir: join(root, "build", "locks"),
      sourceMain: join(root, "cmd", "brera", "main.go"),
      embeddedHTML: "brera.html",
      outputHTML: resolve(root, process.env.BRERA_APP_HTML ?? "brera.html"),
      stagedHTML: "brera.html",
      staging: ".app-staging-",
      lock: "app",
      tag: "brera_app",
      generatorArgs: ["-minify"],
    };
  }
  throw new Error(`unknown desktop build: ${kind}`);
};

const exists = async (path) => {
  try {
    return await lstat(path);
  } catch (error) {
    if (error?.code === "ENOENT") return null;
    throw error;
  }
};

const currentUid = typeof process.getuid === "function" ? process.getuid() : null;
const posixPermissions = process.platform !== "win32";
const caseInsensitivePaths = (settings) => process.platform === "win32" || settings.pathCaseInsensitive === true;
const caseSensitivityCache = new Map();
const caseProbePrefix = ".desktop-case-probe-";
const ownedLocks = new Map();
const publicationIntentPrefix = ".desktop-publication-intent-";
const publicationIntentReleasePrefix = ".desktop-publication-intent-release-";
const ownedIntents = new Map();
const uuidPattern = "[0-9a-f]{8}-[0-9a-f]{4}-[1-5][0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}";
const publicationIntentPattern = new RegExp(`^\\.desktop-publication-intent-(\\d+)-(.+?)-(${uuidPattern})\\.json$`, "iu");
const publicationIntentReleasePattern = new RegExp(`^\\.desktop-publication-intent-release-(${uuidPattern})\\.json$`, "iu");

const processStartTimeFilenameToken = (value) => {
  if (typeof value !== "string" || value.length === 0) return "unknown";
  if (/^\d+$/u.test(value)) return value;
  return `hex${Buffer.from(value, "utf8").toString("hex")}`;
};


const processStartTimeFromFilenameToken = (value) => {
  if (value === "unknown") return null;
  if (/^\d+$/u.test(value)) return value;
  if (/^hex[0-9a-f]+$/iu.test(value)) {
    const encoded = value.slice(3);
    if (encoded.length % 2 !== 0) return null;
    const decoded = Buffer.from(encoded, "hex").toString("utf8");
    if (decoded.length > 0 && Buffer.from(decoded, "utf8").toString("hex").toLowerCase() === encoded.toLowerCase()) return decoded;
  }
  return null;
};

const flipCase = (value) => value.replace(/[a-zA-Z]/g, (character) => character === character.toLowerCase() ? character.toUpperCase() : character.toLowerCase());

async function pathIsCaseInsensitive(parent, settings) {
  if (caseInsensitivePaths(settings)) return true;
  const parentStat = await stat(parent);
  const cacheKey = `${parentStat.dev}:${parentStat.ino}`;
  if (caseSensitivityCache.has(cacheKey)) return caseSensitivityCache.get(cacheKey);
  const startTime = await processStartTime(process.pid);
  const probe = await mkdtemp(join(parent, `${caseProbePrefix}${process.pid}-${processStartTimeFilenameToken(startTime)}-`));
  try {
    const probeStat = await lstat(probe);
    const alias = await exists(join(parent, flipCase(basename(probe))));
    const insensitive = alias?.dev === probeStat.dev && alias?.ino === probeStat.ino;
    caseSensitivityCache.set(cacheKey, insensitive);
    return insensitive;
  } finally {
    await rm(probe, { recursive: true, force: true });
  }
}

const pathChain = (path) => {
  const absolute = resolve(path);
  const root = parse(absolute).root;
  const chain = [];
  for (let current = absolute; ; current = dirname(current)) {
    chain.push(current);
    if (current === root) return chain.reverse();
  }
};

async function assertSafeDirectory(path) {
  let entry;
  try {
    entry = await lstat(path);
  } catch (error) {
    if (error?.code === "ENOENT") throw unsafeDirectory(path, "missing");
    throw error;
  }
  if (!entry.isDirectory() || entry.isSymbolicLink()) throw unsafeDirectory(path, "not a directory or is a symlink");
  if (currentUid != null && entry.uid !== currentUid) throw unsafeDirectory(path, "not owned by this user");
  if (posixPermissions && (entry.mode & 0o022) !== 0) throw unsafeDirectory(path, "writable by another user");
}

async function assertSafePath(path) {
  const chain = pathChain(path);
  for (let index = 0; index < chain.length; index++) {
    const component = chain[index];
    let entry;
    try {
      entry = await lstat(component);
    } catch (error) {
      if (error?.code === "ENOENT") return chain.slice(index);
      throw error;
    }
    if (!entry.isDirectory() || entry.isSymbolicLink()) throw unsafeDirectory(component, "not a directory or is a symlink");
    if (index === chain.length - 1) {
      if (currentUid != null && entry.uid !== currentUid) throw unsafeDirectory(component, "not owned by this user");
      if (posixPermissions && (entry.mode & 0o022) !== 0) throw unsafeDirectory(component, "writable by another user");
    }
  }
  return [];
}

async function requireSafePath(path) {
  if ((await assertSafePath(path)).length !== 0) throw unsafeDirectory(path, "missing");
}

async function ensureSafeDirectory(path) {
  const missing = await assertSafePath(path);
  for (const directory of missing) {
    await assertSafeDirectory(dirname(directory));
    try {
      await mkdir(directory, { mode: 0o700 });
    } catch (error) {
      if (error?.code !== "EEXIST") throw error;
    }
    await assertSafeDirectory(directory);
  }
  const remaining = await assertSafePath(path);
  if (remaining.length !== 0) throw unsafeDirectory(path, "missing");
}

const assertSafeParent = async (path) => {
  await requireSafePath(dirname(path));
};

async function safeRemove(path, options = {}) {
  await assertSafeParent(path);
  await rm(path, options);
}

async function safeRename(source, destination, renameFile = rename) {
  await Promise.all([assertSafeParent(source), assertSafeParent(destination)]);
  await renameFile(source, destination);
}

async function durableRename(source, destination, renameFile, syncParent = syncDirectory) {
  await safeRename(source, destination, renameFile);
  const parents = [...new Set([dirname(source), dirname(destination)])];
  await Promise.all(parents.map((path) => syncParent(path)));
}

const sleep = (milliseconds, signal) => new Promise((resolve, reject) => {
  const timer = setTimeout(done, milliseconds);
  const abort = () => done(cancellation(signal.reason));
  function done(error) {
    clearTimeout(timer);
    signal?.removeEventListener("abort", abort);
    if (error) reject(error);
    else resolve();
  }
  signal?.addEventListener("abort", abort, { once: true });
});

async function createPublicationIntents(locks) {
  const id = randomUUID();
  const getStartTime = locks[0]?.settings.processStartTime ?? processStartTime;
  const intent = { id, priority: `${Date.now()}:${id}`, pid: process.pid, startTime: await getStartTime(process.pid) };
  const name = `${publicationIntentPrefix}${intent.pid}-${processStartTimeFilenameToken(intent.startTime)}-${id}.json`;
  const paths = [];
  try {
    for (const { settings } of locks) {
      const path = join(settings.buildDir, name);
      try {
      await writeFile(path, `${JSON.stringify({ ...intent, active: true })}\n`, { flag: "wx" });
      } catch (error) {
        if (error?.code !== "EEXIST") throw error;
        const existing = JSON.parse(await readFile(path, "utf8"));
        if (existing?.id !== id) throw error;
      }
      ownedIntents.set(path, { id, active: true, intent });
      paths.push(path);
    }
  } catch (error) {
    await releasePublicationIntents(paths, []);
    throw error;
  }
  return { intent, paths };
}

const validPublicationIntent = (intent, id) =>
  intent?.id === id
  && typeof intent.priority === "string"
  && Number.isSafeInteger(intent.pid)
  && intent.pid > 0
  && (intent.startTime == null || typeof intent.startTime === "string")
  && (intent.active === true || intent.active === false);

async function cleanupMalformedPublicationIntents(locks) {
  const parents = new Map(locks.map(({ settings }) => [settings.buildDir, settings]));
  const now = Date.now();
  for (const [parent, settings] of parents) {
    const unknownOwnerGraceMs = settings.unknownOwnerGraceMs ?? defaultUnknownOwnerGraceMs;
    const names = await readdir(parent);
    const intents = new Map();
    for (const name of names) {
      const match = publicationIntentPattern.exec(name);
      if (match) {
        intents.set(match[3].toLowerCase(), { name, pid: Number(match[1]), startTime: processStartTimeFromFilenameToken(match[2]) });
        continue;
      }
    }
    for (const [id, owner] of intents) {
      const { name, pid, startTime } = owner;
      const path = join(parent, name);
      const entry = await exists(path);
      if (!entry?.isFile() || entry.isSymbolicLink() || now - entry.mtimeMs < lockMalformedGraceMs) continue;
      let intent;
      try {
        intent = JSON.parse(await readFile(path, "utf8"));
      } catch {}
      if (validPublicationIntent(intent, id) || pid == null) continue;
      const getStartTime = settings.processStartTime ?? processStartTime;
      const isRunning = settings.processIsRunning ?? processIsRunning;
      const actualStartTime = await getStartTime(pid);
      const ownerStartTime = typeof startTime === "string" && startTime.length > 0 ? startTime : null;
      const identityKnown = ownerStartTime != null
        && typeof actualStartTime === "string"
        && actualStartTime.length > 0;
      const running = isRunning(pid);
      const dead = !running || (identityKnown && ownerStartTime !== actualStartTime);
      if (dead) await safeRemove(path, { force: true });
      else if (now - entry.mtimeMs >= unknownOwnerGraceMs) {
        throw new Error(`desktop publication owner identity requires manual recovery: ${path}`);
      }
    }
    for (const name of names) {
      const match = publicationIntentReleasePattern.exec(name);
      if (!match) continue;
      const path = join(parent, name);
      const entry = await exists(path);
      if (!entry?.isFile() || entry.isSymbolicLink() || now - entry.mtimeMs < lockMalformedGraceMs) continue;
      const intent = intents.get(match[1].toLowerCase());
      if (intent && await exists(join(parent, intent.name))) continue;
      let marker;
      try {
        marker = JSON.parse(await readFile(path, "utf8"));
      } catch {}
      if (marker?.id === match[1].toLowerCase() && Number.isFinite(marker.releasedAt) && now - marker.releasedAt >= lockMalformedGraceMs) {
        await safeRemove(path, { force: true });
      }
    }
  }
}

async function releasePublicationIntents(paths, errors) {
  for (const path of paths.reverse()) {
    const owned = ownedIntents.get(path);
    if (!owned) continue;
    owned.active = false;
    const releasedAt = Date.now();
    const marker = owned && join(dirname(path), `${publicationIntentReleasePrefix}${owned.id}.json`);
    try {
      await writeFile(path, `${JSON.stringify({ ...owned.intent, active: false, releasedAt })}\n`);
    } catch (error) {
      try {
        if (marker) await writeFile(marker, `${JSON.stringify({ id: owned.id, releasedAt })}\n`);
      } catch (markerError) {
        errors.push(markerError);
      }
      errors.push(error);
    }
    try {
      await safeRemove(path, { force: true });
      ownedIntents.delete(path);
      if (marker) await safeRemove(marker, { force: true });
    } catch (error) {
      errors.push(error);
    }
  }
}

async function ownsPublicationTurn(locks, intent) {
  const parents = new Set(locks.map(({ settings }) => settings.buildDir));
  const unknownOwnerGraceMs = locks[0]?.settings.unknownOwnerGraceMs ?? defaultUnknownOwnerGraceMs;
  for (const parent of parents) {
    for (const name of await readdir(parent)) {
      if (!name.startsWith(publicationIntentPrefix) || name.startsWith(publicationIntentReleasePrefix) || !name.endsWith(".json")) continue;
      const path = join(parent, name);
      let other;
      try {
        other = JSON.parse(await readFile(path, "utf8"));
      } catch {
        continue;
      }
      if (other?.id === intent.id || typeof other?.priority !== "string") continue;
      const owned = ownedIntents.get(path);
      if (owned?.id === other.id && !owned.active) {
        await safeRemove(path, { force: true });
        ownedIntents.delete(path);
        continue;
      }
      let releasedAt = Number(other.releasedAt) || 0;
      if (!releasedAt) {
        try {
          const marker = JSON.parse(await readFile(join(parent, `${publicationIntentReleasePrefix}${other.id}.json`), "utf8"));
          releasedAt = Number(marker?.releasedAt) || 0;
        } catch {}
      }
      if (other.active === false || releasedAt) {
        if (releasedAt && Date.now() - releasedAt >= lockMalformedGraceMs) {
          await safeRemove(path, { force: true });
          await safeRemove(join(parent, `${publicationIntentReleasePrefix}${other.id}.json`), { force: true });
          continue;
        }
        return false;
      }
      const ownerStartTime = typeof other.startTime === "string" && other.startTime.length > 0 ? other.startTime : null;
      const actualStartTime = await processStartTime(other.pid);
      const actualOwnerStartTime = typeof actualStartTime === "string" && actualStartTime.length > 0 ? actualStartTime : null;
      const entry = await exists(path);
      const ownerAgeMs = entry ? Math.max(0, Date.now() - entry.mtimeMs) : 0;
      const dead = !processIsRunning(other.pid) || (ownerStartTime && actualOwnerStartTime && ownerStartTime !== actualOwnerStartTime);
      if (dead) {
        await safeRemove(path, { force: true });
        continue;
      }
      if (entry && (!ownerStartTime || actualOwnerStartTime == null) && ownerAgeMs >= unknownOwnerGraceMs) {
        throw new Error(`desktop publication owner identity requires manual recovery: ${path}`);
      }
      if (other.priority < intent.priority || (other.priority === intent.priority && other.id < intent.id)) return false;
    }
  }
  return true;
}

async function cleanupOrphanedCaseProbes(parent, settings = {}) {
  if (!(await exists(parent))?.isDirectory()) return;
  await requireSafePath(parent);
  const getStartTime = settings.processStartTime ?? processStartTime;
  const isRunning = settings.processIsRunning ?? processIsRunning;
  for (const name of await readdir(parent)) {
    if (!name.startsWith(caseProbePrefix)) continue;
    const match = new RegExp(`^${escapeRegExp(caseProbePrefix)}(\\d+)-(.+)-`).exec(name);
    if (!match || !(await exists(join(parent, name)))?.isDirectory()) continue;
    const pid = Number(match[1]);
    const ownerStartTime = processStartTimeFromFilenameToken(match[2]);
    const actualStartTime = await getStartTime(pid);
    const dead = !isRunning(pid) || (ownerStartTime && actualStartTime && ownerStartTime !== actualStartTime);
    if (dead) await safeRemove(join(parent, name), { recursive: true, force: true });
  }
}

async function cleanupOrphanedStaging(settings) {
  await requireSafePath(settings.buildDir);
  for (const name of await readdir(settings.buildDir)) {
    if (!name.startsWith(settings.staging)) continue;
    const staging = join(settings.buildDir, name);
    if (await exists(join(staging, undrainedStagingMarker))) {
      throw new Error(`desktop staging requires manual recovery: ${staging}`);
    }
    await safeRemove(staging, { recursive: true, force: true });
  }
}

const temporaryPrefix = (settings, output, kind) => `.${settings.lock}-${basename(output)}-${kind}-`;

const temporaryDirectoryMatches = (settings, temporary, output, kind) => {
  const name = basename(temporary);
  return name.startsWith(temporaryPrefix(settings, output, kind));
};

const publicationName = (name, settings, names) => {
  const current = new RegExp(`^\\.${escapeRegExp(settings.lock)}-(.+)-(publish|backup)-[^/]+$`).exec(name);
  if (current && names.has(current[1])) {
    return { target: current[1], kind: current[2] };
  }
  return null;
};

async function recoverOrphanedPublications(parent, settings, allowedNames) {
  const parentEntry = await exists(parent);
  if (!parentEntry) return;
  await requireSafePath(parent);
  let names;
  try {
    names = await readdir(parent);
  } catch (error) {
    if (error?.code === "ENOENT") return;
    throw error;
  }
  for (const name of names) {
    const publication = publicationName(name, settings, allowedNames);
    if (!publication || !(await exists(join(parent, name)))?.isDirectory()) continue;
    const temporary = join(parent, name);
    if (publication.kind !== "backup") {
      await safeRemove(temporary, { recursive: true, force: true });
      continue;
    }
    const previous = join(temporary, "previous");
    const target = join(parent, publication.target);
    if (await exists(target)) {
      throw new Error(`orphaned desktop publication backup conflicts with existing output: ${target}`);
    }
    if (await exists(previous)) {
      await assertDesktopBackup(previous);
      await safeRename(previous, target);
    }
    await safeRemove(temporary, { recursive: true, force: true });
  }
}

const transactionPrefix = (settings) => `.desktop-${settings.lock}-transaction-`;

const escapeRegExp = (value) => value.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

function artifactNames(settings) {
  if (settings.artifactNames) return new Set(settings.artifactNames);
  const names = new Set([settings.binary, `${settings.binary}.exe`]);
  for (const [goos, goarch] of targets) names.add(`${settings.allName}-${goos}-${goarch}${goos === "windows" ? ".exe" : ""}`);
  return names;
}

async function canonicalPath(path, settings) {
  if (settings.pathIdentity) return await settings.pathIdentity(path);
  let current = resolve(path);
  const suffix = [];
  while (true) {
    try {
      const entry = await lstat(current, { bigint: true });
      if (entry.isDirectory()) {
        const ancestor = await realpath(current);
        const identity = `directory:${entry.dev}:${entry.ino}`;
        if (suffix.length === 0) return identity;
        const name = join(...suffix);
        return `${identity}/${await pathIsCaseInsensitive(ancestor, settings) ? name.normalize("NFC").toLowerCase() : name}`;
      }
    } catch (error) {
      if (error?.code !== "ENOENT") throw error;
    }
    const parent = dirname(current);
    if (parent === current) return current;
    suffix.unshift(basename(current));
    current = parent;
  }
}

const samePath = async (left, right, settings) => (await canonicalPath(left, settings)) === (await canonicalPath(right, settings));
const sameName = (left, right, settings) => caseInsensitivePaths(settings) ? left.toLowerCase() === right.toLowerCase() : left === right;

function validateArtifacts(artifacts, outputDir, settings) {
  if (!Array.isArray(artifacts)) throw new TypeError("desktop artifacts must be an array");
  const outputRoot = resolve(outputDir);
  const names = new Set();
  for (const artifact of artifacts) {
    const name = artifact?.name;
    if (typeof name !== "string" || name === "" || name === "." || name === ".." || name.includes("/") || name.includes("\\") || basename(name) !== name) {
      throw new Error(`invalid desktop artifact name: ${String(name)}`);
    }
    if (dirname(resolve(outputDir, name)) !== outputRoot) throw new Error(`desktop artifact escapes output directory: ${name}`);
    const key = caseInsensitivePaths(settings) ? name.normalize("NFC").toLowerCase() : name;
    if (names.has(key)) throw new Error(`duplicate desktop artifact name: ${name}`);
    names.add(key);
  }
}

async function publicationScope(settings, state) {
  if (state.version !== 1 || state.kind !== settings.lock || !["publishing", "committed"].includes(state.phase) || !(await samePath(state.outputDir, settings.outputDir, settings)) || !Array.isArray(state.entries)) return false;
  const names = artifactNames(settings);
  for (const entry of state.entries) {
    if (!entry || typeof entry.output !== "string") return false;
    if (typeof entry.publishing !== "boolean" || typeof entry.published !== "boolean" || (entry.publishing && entry.published)) return false;
    if (entry.publishedDigest != null && !/^[0-9a-f]{64}$/u.test(entry.publishedDigest)) return false;
    if ((entry.publishing || entry.published) && entry.publishedDigest == null) return false;
    if (entry.retired != null && (typeof entry.retired !== "boolean" || entry.publishing || entry.published || entry.publishedDigest != null || entry.pendingDir != null)) return false;
    const output = entry.output;
    const artifact = await samePath(dirname(output), settings.outputDir, settings) && [...names].some((name) => sameName(basename(output), name, settings));
    if (!(await samePath(output, settings.outputHTML, settings)) && !artifact) return false;
    const parent = dirname(resolve(output));
    for (const [temporary, kind] of [[entry.pendingDir, "publish"], [entry.backupDir, "backup"]]) {
      if (temporary == null) continue;
      if (typeof temporary !== "string" || dirname(resolve(temporary)) !== parent) return false;
      if (!temporaryDirectoryMatches(settings, temporary, output, kind)) return false;
    }
    if (entry.backup != null) {
      if (typeof entry.backup !== "string" || entry.backupDir == null) return false;
      const expected = join(entry.backupDir, "previous");
      if (!(await exists(dirname(entry.backup)))) {
        if (resolve(entry.backup) !== resolve(expected)) return false;
      } else if (!(await samePath(entry.backup, expected, settings))) return false;
    }
  }
  return true;
}

async function transactionPathsAreSafe(state) {
  for (const entry of state.entries) {
    try {
      const parent = dirname(resolve(entry.output));
      if (!(await lstat(parent)).isDirectory()) return false;
      await requireSafePath(parent);
    } catch (error) {
      if (error?.code === "ENOENT") return false;
      throw error;
    }
    for (const temporary of [entry.pendingDir, entry.backupDir]) {
      if (temporary == null) continue;
      try {
        if (!(await lstat(temporary)).isDirectory()) return false;
      } catch (error) {
        if (error?.code !== "ENOENT") throw error;
      }
    }
  }
  return true;
}

async function writeTransaction(transaction) {
  await assertSafeParent(transaction.path);
  const temporary = `${transaction.path}.${randomUUID()}.tmp`;
  await writeFile(temporary, `${JSON.stringify(transaction.state)}\n`);
  await transaction.syncFile(temporary);
  await durableRename(temporary, transaction.path, rename, transaction.syncDirectory);
}

async function desktopPublishedDigest(path) {
  const entry = await lstat(path);
  if (!entry.isFile() || entry.isSymbolicLink()) throw new Error(`desktop published output is not a regular file: ${path}`);
  return createHash("sha256").update(await readFile(path)).digest("hex");
}

async function desktopExistingDigest(path) {
  const entry = await lstat(path);
  if (entry.isSymbolicLink()) return createHash("sha256").update("symlink\0").update(await readlink(path)).digest("hex");
  if (!entry.isFile()) throw new Error(`desktop existing output is not a regular file: ${path}`);
  return createHash("sha256").update(await readFile(path)).digest("hex");
}

async function assertDesktopBackup(path, metadata = null, state = null) {
  const fileEntry = await lstat(path);
  if (fileEntry.isSymbolicLink()) {
    if (metadata?.originalDigest != null
      && await desktopExistingDigest(path) === metadata.originalDigest) return;
    throw new Error(`desktop publication backup requires manual recovery: ${path}`);
  }
  if (!fileEntry.isFile()) throw new Error(`desktop publication backup requires manual recovery: ${path}`);
}

async function recoverTransaction(path, settings) {
  let state;
  try {
    state = JSON.parse(await readFile(path, "utf8"));
  } catch (error) {
    if (error?.code === "ENOENT") return;
    throw new Error(`invalid desktop publication journal requires manual recovery: ${path}`, { cause: error });
  }
  if (typeof state?.outputDir !== "string" || !(await publicationScope(settings, state)) || !(await transactionPathsAreSafe(state))) {
    throw new Error(`invalid desktop publication journal requires manual recovery: ${path}`);
  }
  for (const entry of state.entries) {
    if (entry.backup && await exists(entry.backup)) await assertDesktopBackup(entry.backup, entry, state);
  }
  if (state.phase === "committed") {
    const missing = [];
    for (const entry of state.entries) {
      if (entry.published) {
        if (!(await exists(entry.output))) {
          if (!entry.backup || !(await exists(entry.backup))) throw new Error(`desktop committed publication conflict requires manual recovery: ${entry.output}`);
          missing.push(entry);
        } else if (await desktopPublishedDigest(entry.output) !== entry.publishedDigest) {
          throw new Error(`desktop committed publication conflict requires manual recovery: ${entry.output}`);
        }
      } else if (!entry.retired && entry.output && !(await exists(entry.output))) {
        throw new Error(`desktop committed publication conflict requires manual recovery: ${entry.output}`);
      }
    }
    if (missing.length > 0) {
      for (const entry of state.entries) {
        if (entry.backup && !(await exists(entry.backup))) throw new Error(`desktop committed publication missing required backup requires manual recovery: ${entry.output}`);
      }
      for (const entry of [...state.entries].reverse()) {
        if (entry.published && await exists(entry.output)) await safeRemove(entry.output, { recursive: true, force: true });
        if (entry.backup && await exists(entry.backup)) await safeRename(entry.backup, entry.output);
        if (entry.backupDir) await safeRemove(entry.backupDir, { recursive: true, force: true });
        if (entry.pendingDir) await safeRemove(entry.pendingDir, { recursive: true, force: true });
      }
      await safeRemove(path, { force: true });
      return;
    }
    await Promise.all(state.entries.map(async ({ backupDir, pendingDir }) => {
      if (backupDir) await safeRemove(backupDir, { recursive: true, force: true });
      if (pendingDir) await safeRemove(pendingDir, { recursive: true, force: true });
    }));
    await safeRemove(path, { force: true });
    return;
  }
  const restored = new Set();
  for (const entry of state.entries) {
    const outputExists = await exists(entry.output);
    const backupExists = entry.backup ? await exists(entry.backup) : false;
    if (backupExists) await assertDesktopBackup(entry.backup, entry, state);
    if (entry.hadOutput && (entry.published || entry.publishing || entry.retired) && !backupExists) {
      let restoredDigest = null;
      if (outputExists && entry.originalDigest != null) {
        try {
          restoredDigest = await desktopExistingDigest(entry.output);
        } catch (error) {
          throw new Error(`desktop publication missing required backup requires manual recovery: ${entry.output}`, { cause: error });
        }
      }
      if (restoredDigest !== entry.originalDigest) {
        throw new Error(`desktop publication missing required backup requires manual recovery: ${entry.output}`);
      }
      restored.add(entry);
      continue;
    }
    if (!(entry.published || entry.publishing || entry.retired) && backupExists && outputExists) {
      throw new Error(`desktop publication conflict requires manual recovery: ${entry.output}`);
    }
    if (entry.published || entry.publishing) {
      if (!outputExists) {
        if (entry.hadOutput && !backupExists) throw new Error(`desktop publication conflict requires manual recovery: ${entry.output}`);
      } else {
        let digest;
        try {
          digest = await desktopPublishedDigest(entry.output);
        } catch (error) {
          throw new Error(`desktop publication conflict requires manual recovery: ${entry.output}`, { cause: error });
        }
        if (digest !== entry.publishedDigest) throw new Error(`desktop publication conflict requires manual recovery: ${entry.output}`);
      }
    }
  }
  for (const entry of [...state.entries].reverse()) {
    if (restored.has(entry)) {
      if (entry.backupDir) await safeRemove(entry.backupDir, { recursive: true, force: true });
      if (entry.pendingDir) await safeRemove(entry.pendingDir, { recursive: true, force: true });
      continue;
    }
    if (entry.published || entry.publishing) await safeRemove(entry.output, { recursive: true, force: true });
    if (entry.backup && await exists(entry.backup)) await safeRename(entry.backup, entry.output);
    if (entry.backupDir) await safeRemove(entry.backupDir, { recursive: true, force: true });
    if (entry.pendingDir) await safeRemove(entry.pendingDir, { recursive: true, force: true });
  }
  if (state.createdOutput) {
    await assertSafeParent(state.outputDir);
    await rmdir(state.outputDir).catch((error) => {
    if (error?.code !== "ENOENT" && error?.code !== "ENOTEMPTY") throw error;
    });
  }
  await safeRemove(path, { force: true });
}

async function recoverTransactionsUnlocked(settings) {
  const parent = settings.buildDir;
  const parentEntry = await exists(parent);
  if (!parentEntry) return;
  await requireSafePath(parent);
  for (const name of await readdir(parent)) {
    if (!name.startsWith(transactionPrefix(settings))) continue;
    if (name.endsWith(".json")) await recoverTransaction(join(parent, name), settings);
    else if (name.endsWith(".tmp")) await safeRemove(join(parent, name), { force: true });
  }
}

async function recoverOrphansUnlocked(settings) {
  await recoverTransactionsUnlocked(settings);
  const probeParents = new Set([dirname(settings.outputDir), dirname(settings.outputHTML)]);
  for (const parent of probeParents) await cleanupOrphanedCaseProbes(parent, settings);
  await cleanupOrphanedStaging(settings);
  await recoverOrphanedPublications(settings.outputDir, settings, artifactNames(settings));
  await recoverOrphanedPublications(dirname(settings.outputHTML), settings, new Set([basename(settings.outputHTML)]));
}

async function cleanupRotatedBuildLocks(settings, lock) {
  const getStartTime = settings.processStartTime ?? processStartTime;
  const isRunning = settings.processIsRunning ?? processIsRunning;
  const unknownOwnerGraceMs = Number.isFinite(settings.unknownOwnerGraceMs) && settings.unknownOwnerGraceMs > 0 ? settings.unknownOwnerGraceMs : defaultUnknownOwnerGraceMs;
  const prefix = `${basename(lock)}.stale-`;
  for (const name of await readdir(settings.buildDir)) {
    if (!name.startsWith(prefix) || !new RegExp(`^${escapeRegExp(prefix)}${uuidPattern}$`, "iu").test(name)) continue;
    const path = join(settings.buildDir, name);
    const entry = await lstat(path).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (!entry) continue;
    if (!entry.isFile() || entry.isSymbolicLink()) continue;
    let owner;
    try {
      owner = JSON.parse(await readFile(path, "utf8"));
    } catch {
      continue;
    }
    if (!Number.isSafeInteger(owner?.pid) || owner.pid <= 0 || (owner.startTime != null && typeof owner.startTime !== "string") || !new RegExp(`^${uuidPattern}$`, "iu").test(owner?.nonce) || !Number.isFinite(owner?.createdAt)) continue;
    const actualStartTime = await getStartTime(owner.pid);
    const identityKnown = typeof owner.startTime === "string"
      && owner.startTime.length > 0
      && typeof actualStartTime === "string"
      && actualStartTime.length > 0;
    const running = isRunning(owner.pid);
    if (running && identityKnown && owner.startTime !== actualStartTime) {
      await safeRemove(path, { force: true });
      continue;
    }
    if (running) {
      if (identityKnown || Date.now() - entry.mtimeMs < unknownOwnerGraceMs) continue;
      throw new Error(`desktop rotated build lock owner identity requires manual recovery: ${path}`);
    }
    await safeRemove(path, { force: true });
  }
}

async function acquireBuildLock(settings, signal, wait = true) {
  const lock = join(settings.buildDir, `.${settings.lock}-build-lock`);
  if (!settings.processStartTime && !settings.processIsRunning && !settings.lockHeartbeat) {
    await requireSafePath(settings.buildDir);
    await cleanupRotatedBuildLocks(settings, lock);
    const nonce = randomUUID();
    const releaseKernel = await acquireKernelBuildLock(lock, {
      token: nonce,
      signal,
      tryOnly: !wait,
      unknownOwnerGraceMs: settings.unknownOwnerGraceMs,
      onLoss: settings.onLockFailure,
    });
    if (!releaseKernel) return null;
    const owned = { nonce, active: 1, releasedAt: 0, heartbeat: null, kernel: true };
    ownedLocks.set(lock, owned);
    return async () => {
      const current = ownedLocks.get(lock);
      if (current?.nonce !== nonce) return;
      current.active = 0;
      ownedLocks.delete(lock);
      await releaseKernel();
    };
  }
  const getStartTime = settings.processStartTime ?? processStartTime;
  const isRunning = settings.processIsRunning ?? processIsRunning;
  const leaseMs = Number.isFinite(settings.lockLeaseMs) && settings.lockLeaseMs > 0 ? settings.lockLeaseMs : defaultLockLeaseMs;
  const unknownOwnerGraceMs = Number.isFinite(settings.unknownOwnerGraceMs) && settings.unknownOwnerGraceMs > 0 ? settings.unknownOwnerGraceMs : defaultUnknownOwnerGraceMs;
  const heartbeatMs = Math.max(25, Math.floor(leaseMs / 3));
  const ownStartTime = await getStartTime(process.pid);
  await requireSafePath(settings.buildDir);
  await cleanupRotatedBuildLocks(settings, lock);
  while (true) {
    if (signal.aborted) throw cancellation(signal.reason);
    try {
      const nonce = randomUUID();
      await requireSafePath(settings.buildDir);
      await writeFile(lock, `${JSON.stringify({ pid: process.pid, startTime: ownStartTime, nonce, createdAt: Date.now() })}\n`, { flag: "wx" });
      const owned = { nonce, active: 1, releasedAt: 0, heartbeat: null };
      ownedLocks.set(lock, owned);
      const heartbeat = async () => {
        if (owned.active === 0) return;
        let handle;
        try {
          if (settings.lockHeartbeat) {
            await settings.lockHeartbeat(lock, nonce);
          } else {
            handle = await open(lock, "r+");
            const owner = JSON.parse(await handle.readFile("utf8"));
            if (owner?.nonce !== nonce) throw new Error("desktop build lock ownership changed");
            if (owned.active !== 0) {
              const now = new Date();
              await handle.utimes(now, now);
            }
          }
        } catch (error) {
          if (owned.active !== 0) {
            clearInterval(owned.heartbeat);
            const failure = new Error(`desktop build lock heartbeat failed: ${lock}`, { cause: error });
            settings.onLockFailure?.(failure);
          }
        } finally {
          await handle?.close().catch(() => {});
        }
      };
      owned.heartbeat = setInterval(() => void heartbeat(), heartbeatMs);
      owned.heartbeat.unref?.();
      return async () => {
        const current = ownedLocks.get(lock);
        if (current?.nonce === nonce) {
          current.active = Math.max(0, current.active - 1);
          current.releasedAt = Date.now();
          clearInterval(current.heartbeat);
        }
        try {
          const owner = JSON.parse(await readFile(lock, "utf8"));
          if (owner?.nonce === nonce) {
            await safeRemove(lock, { force: true });
            ownedLocks.delete(lock);
          } else if (current?.nonce === nonce) ownedLocks.delete(lock);
        } catch (error) {
          if (error?.code !== "ENOENT" && !(error instanceof SyntaxError)) throw error;
          if (error?.code === "ENOENT") ownedLocks.delete(lock);
        }
      };
    } catch (error) {
      if (error?.code !== "EEXIST") throw error;
      let owner;
      let malformed = false;
      let lockStat;
      try {
        lockStat = await lstat(lock);
      } catch (statError) {
        if (statError?.code === "ENOENT") continue;
        throw statError;
      }
      if (!lockStat.isFile()) malformed = true;
      else {
        try {
          owner = JSON.parse(await readFile(lock, "utf8"));
        } catch (readError) {
          if (readError?.code === "ENOENT") continue;
          malformed = true;
        }
      }
      const age = Date.now() - lockStat.mtimeMs;
      const ownerStartTime = await getStartTime(owner?.pid);
      const recordedStartTime = typeof owner?.startTime === "string" && owner.startTime.length > 0 ? owner.startTime : null;
      const owned = ownedLocks.get(lock);
      const ownOrphan = owned && owner?.nonce === owned.nonce && owned.active === 0 && Date.now() - owned.releasedAt >= lockMalformedGraceMs;
      const identityUnavailable = recordedStartTime == null || ownerStartTime == null || ownerStartTime === "";
      const running = !malformed && isRunning(owner?.pid);
      const stale = !malformed && (ownOrphan
        || !running
        || (recordedStartTime && ownerStartTime && recordedStartTime !== ownerStartTime));
      if ((malformed && age >= lockMalformedGraceMs) || (running && identityUnavailable && age >= unknownOwnerGraceMs)) {
        throw new Error(`desktop build lock owner identity requires manual recovery: ${lock}`);
      }
      if (stale) {
        if (lockStat.isDirectory() && (await readdir(lock)).length !== 0) {
          throw new Error(`unsafe desktop build lock requires manual recovery: ${lock}`);
        }
        const stale = `${lock}.stale-${randomUUID()}`;
        try {
          await rename(lock, stale);
        } catch (renameError) {
          if (renameError?.code === "ENOENT") continue;
          throw renameError;
        }
        if (lockStat.isDirectory()) {
          try {
            await rmdir(stale);
          } catch (removeError) {
            if (removeError?.code === "ENOTEMPTY") throw new Error(`unsafe desktop build lock requires manual recovery: ${stale}`);
            throw removeError;
          }
        } else await safeRemove(stale, { force: true });
        ownedLocks.delete(lock);
        continue;
      }
      if (!wait) return null;
      await sleep(100, signal);
    }
  }
}

async function withPublicationPathLocks(settings, paths, signal, action) {
  const controller = new AbortController();
  const operationSignal = signal ? AbortSignal.any([signal, controller.signal]) : controller.signal;
  const lockFailed = (error) => controller.abort(error);
  const publicationLockDir = settings.publicationLockDir ?? join(root, "build", "locks");
  const sharedLockSettings = {
    buildDir: publicationLockDir,
    lock: "desktop-publication",
    processStartTime: settings.processStartTime,
    processIsRunning: settings.processIsRunning,
    lockLeaseMs: settings.lockLeaseMs,
    lockHeartbeat: settings.lockHeartbeat,
    unknownOwnerGraceMs: settings.unknownOwnerGraceMs,
    onLockFailure: lockFailed,
  };
  await ensureSafeDirectory(sharedLockSettings.buildDir);
  const releaseShared = await acquireBuildLock(sharedLockSettings, operationSignal);
  const locks = [];
  const releases = [];
  const releaseErrors = [];
  let intentPaths = [];
  let result;
  let actionError;
  let failed = false;
  const releaseInnerLocks = async () => {
    for (const release of releases.splice(0).reverse()) {
      try {
        await release();
      } catch (error) {
        releaseErrors.push(error);
      }
    }
  };
  try {
    for (const path of paths) {
      const parent = dirname(path);
      await requireSafePath(parent);
      const identity = await settings.publicationLockIdentity?.(path);
      const key = identity?.key ?? await canonicalPath(path, settings);
      const canonicalParent = identity?.buildDir ?? await realpath(parent);
      const parentCaseInsensitive = identity ? false : await pathIsCaseInsensitive(canonicalParent, settings);
      const parentStat = identity ? null : await stat(canonicalParent);
      const lockKey = identity?.key ?? (parentCaseInsensitive ? `directory:${parentStat.dev}:${parentStat.ino}:${canonicalParent}` : `path:${key}`);
      const lockName = identity?.lock ?? `desktop-publish-path-${createHash("sha256").update(lockKey).digest("hex").slice(0, 32)}`;
      if (locks.some((lock) => lock.key === lockKey)) continue;
      locks.push({
        key: lockKey,
        settings: {
          buildDir: canonicalParent,
          lock: lockName,
          processStartTime: settings.processStartTime,
          processIsRunning: settings.processIsRunning,
          lockLeaseMs: settings.lockLeaseMs,
          lockHeartbeat: settings.lockHeartbeat,
          unknownOwnerGraceMs: settings.unknownOwnerGraceMs,
          onLockFailure: lockFailed,
        },
      });
    }
    locks.sort((left, right) => left.key === right.key ? 0 : left.key < right.key ? -1 : 1);
    await cleanupMalformedPublicationIntents(locks);
    const publicationIntent = await createPublicationIntents(locks);
    intentPaths = publicationIntent.paths;
    while (true) {
      if (!(await ownsPublicationTurn(locks, publicationIntent.intent))) {
        await sleep(10, operationSignal);
        continue;
      }
      let blocked = false;
      for (const lock of locks) {
        await requireSafePath(lock.settings.buildDir);
        const release = await acquireBuildLock(lock.settings, operationSignal, false);
        if (!release) {
          blocked = true;
          break;
        }
        releases.push(release);
      }
      if (!blocked) break;
      await releaseInnerLocks();
      if (releaseErrors.length !== 0) throw releaseErrors[0];
      await sleep(10 + Math.floor(Math.random() * 21), operationSignal);
    }
    result = await action(operationSignal);
  } catch (error) {
    failed = true;
    actionError = error;
  }
  await releaseInnerLocks();
  await releasePublicationIntents(intentPaths, releaseErrors);
  try {
    await releaseShared();
  } catch (error) {
    releaseErrors.push(error);
  }
  if (failed) {
    if (releaseErrors.length === 0) throw actionError;
    throw new AggregateError([actionError, ...releaseErrors], "desktop publication failed and lock cleanup was incomplete", { cause: actionError });
  }
  if (releaseErrors.length !== 0) throw new AggregateError(releaseErrors, "desktop publication lock cleanup was incomplete");
  return result;
}

const publicationPaths = (settings) => [settings.outputHTML, settings.outputDir];

async function recoverTransactions(settings, signal) {
  return await withPublicationPathLocks(settings, publicationPaths(settings), signal, async () => await recoverTransactionsUnlocked(settings));
}

async function recoverOrphans(settings, signal) {
  return await withPublicationPathLocks(settings, publicationPaths(settings), signal, async () => await recoverOrphansUnlocked(settings));
}

async function withBuildLock(settings, action) {
  const inheritedLock = join(settings.buildDir, `.${settings.lock}-build-lock`);
  const inherited = process.env.BRERA_BUILD_LOCK_HELD === "1" && await ownsKernelBuildLock(inheritedLock);
  const controller = new AbortController();
  const handlers = [["SIGINT", () => controller.abort("SIGINT")], ["SIGTERM", () => controller.abort("SIGTERM")]];
  for (const [signal, handler] of handlers) process.once(signal, handler);
  let release;
  let inheritedMonitor;
  try {
    await ensureSafeDirectory(settings.buildDir);
    if (!inherited) {
      release = await acquireBuildLock({
        ...settings,
        onLockFailure: (error) => controller.abort(error),
      }, controller.signal);
    } else {
      const token = process.env.BRERA_BUILD_LOCK_TOKEN;
      inheritedMonitor = setInterval(() => {
        void ownsKernelBuildLock(inheritedLock, token).then((owned) => {
          if (!owned) controller.abort(new Error(`desktop build lock ownership lost: ${inheritedLock}`));
        });
      }, 100);
      inheritedMonitor.unref?.();
    }
    await ensureSafeDirectory(dirname(settings.outputHTML));
    await recoverOrphans(settings, controller.signal);
    return await action(controller.signal);
  } finally {
    for (const [signal, handler] of handlers) process.removeListener(signal, handler);
    clearInterval(inheritedMonitor);
    if (release) await release();
  }
}

async function copyArtifact(source, destination, sync = syncFile) {
  await Promise.all([assertSafeParent(source), assertSafeParent(destination)]);
  await copyFile(source, destination);
  await assertSafeParent(destination);
  await chmod(destination, (await stat(source)).mode);
  await sync(destination);
}

async function moveArtifact(source, destination, sync = syncFile) {
  await sync(source);
  try {
    await safeRename(source, destination);
    return false;
  } catch (error) {
    if (error?.code !== "EXDEV") throw error;
    await copyArtifact(source, destination, sync);
    return true;
  }
}

async function prepareOutputDirectory(outputDir) {
  const parent = dirname(outputDir);
  await ensureSafeDirectory(parent);
  const existing = await exists(outputDir);
  if (existing) {
    await requireSafePath(outputDir);
    return false;
  }
  await mkdir(outputDir, { mode: 0o700 });
  await requireSafePath(outputDir);
  return true;
}

async function outputDirectoryWouldBeCreated(outputDir) {
  await requireSafePath(dirname(outputDir));
  const existing = await exists(outputDir);
  if (!existing) return true;
  await requireSafePath(outputDir);
  return false;
}

async function beginTransaction({ outputDir, journalDir, createdOutput, settings, syncFile: sync = syncFile, syncDirectory: syncParent = syncDirectory }) {
  await ensureSafeDirectory(journalDir);
  const path = join(journalDir, `${transactionPrefix(settings)}${randomUUID()}.json`);
  const transaction = {
    path,
    state: { version: 1, phase: "publishing", kind: settings.lock, outputDir, createdOutput, entries: [] },
    syncFile: sync,
    syncDirectory: syncParent,
  };
  await writeTransaction(transaction);
  return transaction;
}

async function publishFile(transaction, settings, staged, output, renameFile = rename, signal) {
  throwIfCancelled(signal);
  const parent = dirname(output);
  await ensureSafeDirectory(parent);
  const pendingDir = await mkdtemp(join(parent, temporaryPrefix(settings, output, "publish")));
  const pending = join(pendingDir, basename(output));
  const entry = { output, pendingDir, pending, backupDir: null, backup: null, hadOutput: false, originalDigest: null, publishedDigest: null, publishing: false, published: false };
  transaction.state.entries.push(entry);
  await writeTransaction(transaction);
  try {
    const copied = await moveArtifact(staged, pending, transaction.syncFile);
    entry.publishedDigest = await desktopPublishedDigest(pending);
    await writeTransaction(transaction);
    throwIfCancelled(signal);
    const existing = await exists(output);
    if (existing) {
      if (existing.isDirectory()) throw new Error(`desktop output is not a file: ${output}`);
      entry.hadOutput = true;
      entry.originalDigest = await desktopExistingDigest(output);
      entry.backupDir = await mkdtemp(join(parent, temporaryPrefix(settings, output, "backup")));
      entry.backup = join(entry.backupDir, "previous");
      await writeTransaction(transaction);
      throwIfCancelled(signal);
      if (await desktopExistingDigest(output) !== entry.originalDigest) throw new Error(`desktop output changed during publication: ${output}`);
      await durableRename(output, entry.backup, renameFile, transaction.syncDirectory);
    }
    throwIfCancelled(signal);
    entry.publishing = true;
    await writeTransaction(transaction);
    await durableRename(pending, output, renameFile, transaction.syncDirectory);
    entry.publishing = false;
    entry.published = true;
    await writeTransaction(transaction);
    if (copied) await safeRemove(staged, { force: true });
  } catch (error) {
    throw error;
  }
  return {
    entry,
  };
}

async function retireArtifact(transaction, settings, output, renameFile = rename, signal) {
  throwIfCancelled(signal);
  const existing = await exists(output);
  if (!existing) return;
  if (existing.isDirectory()) throw new Error(`desktop output is not a file: ${output}`);
  const parent = dirname(output);
  const entry = { output, pendingDir: null, pending: null, backupDir: null, backup: null, hadOutput: true, originalDigest: await desktopExistingDigest(output), publishedDigest: null, publishing: false, published: false, retired: false };
  transaction.state.entries.push(entry);
  await writeTransaction(transaction);
  entry.backupDir = await mkdtemp(join(parent, temporaryPrefix(settings, output, "backup")));
  entry.backup = join(entry.backupDir, "previous");
  await writeTransaction(transaction);
  throwIfCancelled(signal);
  if (await desktopExistingDigest(output) !== entry.originalDigest) throw new Error(`desktop output changed during publication: ${output}`);
  await durableRename(output, entry.backup, renameFile, transaction.syncDirectory);
  entry.retired = true;
  await writeTransaction(transaction);
}

const throwIfCancelled = (signal) => {
  if (signal?.aborted) throw cancellation(signal.reason);
};

async function rollbackTransaction(transaction, settings) {
  await recoverTransaction(transaction.path, settings);
}

async function commitTransaction(transaction, settings, onCommitted) {
  transaction.state.phase = "committed";
  await writeTransaction(transaction);
  await onCommitted?.();
  await recoverTransaction(transaction.path, settings);
}

async function publishDesktop({ artifacts, outputDir, stagedHTML, outputHTML, renameFile = rename, signal, journalDir = dirname(outputDir), recoverySettings, onCommitted, syncFile: sync = syncFile, syncDirectory: syncParent = syncDirectory }) {
  const scope = recoverySettings ?? { buildDir: journalDir, lock: "direct", outputDir, outputHTML, artifactNames: artifacts.map(({ name }) => name) };
  validateArtifacts(artifacts, outputDir, scope);
  const managedNames = [...artifactNames(scope)];
  validateArtifacts(managedNames.map((name) => ({ name })), outputDir, scope);
  const activeNames = new Set(artifacts.map(({ name }) => caseInsensitivePaths(scope) ? name.normalize("NFC").toLowerCase() : name));
  for (const { name } of artifacts) {
    if (!managedNames.some((managed) => sameName(managed, name, scope))) throw new Error(`unmanaged desktop artifact: ${name}`);
  }
  for (const name of managedNames) {
    if (await samePath(outputHTML, join(outputDir, name), scope)) {
      throw new Error(`desktop HTML output aliases artifact path: ${name}`);
    }
  }
  await Promise.all([requireSafePath(dirname(outputHTML)), ensureSafeDirectory(journalDir), requireSafePath(dirname(outputDir))]);
  return await withPublicationPathLocks(scope, [outputHTML, outputDir], signal, async (operationSignal) => {
    const created = await outputDirectoryWouldBeCreated(outputDir);
    const transaction = await beginTransaction({ outputDir, journalDir, createdOutput: created, settings: scope, syncFile: sync, syncDirectory: syncParent });
    try {
      await prepareOutputDirectory(outputDir);
      for (const name of managedNames) {
        const key = caseInsensitivePaths(scope) ? name.normalize("NFC").toLowerCase() : name;
        if (!activeNames.has(key)) await retireArtifact(transaction, scope, join(outputDir, name), renameFile, operationSignal);
      }
      for (const { staged, name } of artifacts) {
        throwIfCancelled(operationSignal);
        await publishFile(transaction, scope, staged, join(outputDir, name), renameFile, operationSignal);
      }
      throwIfCancelled(operationSignal);
      await publishFile(transaction, scope, stagedHTML, outputHTML, renameFile, operationSignal);
      throwIfCancelled(operationSignal);
      await commitTransaction(transaction, scope, onCommitted);
      throwIfCancelled(operationSignal);
    } catch (error) {
      await rollbackTransaction(transaction, scope);
      throw error;
    }
  });
}

function desktopGoCache(staging, environment = process.env) {
  if (environment.GOCACHE != null) return { path: environment.GOCACHE, create: false };
  return { path: join(staging, "go-cache"), create: true };
}

function desktopGoBuildEnvironment(goEnv, goos, goarch) {
  return { ...goEnv, GOOS: goos, GOARCH: goarch, CGO_ENABLED: "0", GOWORK: "off" };
}

async function buildDesktop(kind, args = process.argv.slice(2)) {
  const all = parseArgs(kind, args);
  const settings = config(kind);
  const lock = join(settings.buildDir, `.${settings.lock}-build-lock`);
  const inherited = process.env.BRERA_BUILD_LOCK_HELD === "1";
  if (inherited && !await ownsKernelBuildLock(lock)) {
    throw new Error(`desktop build lock ownership lost: ${lock}`);
  }
  if (!inherited) {
    const code = await runKernelBuildCommand(lock, process.execPath, [fileURLToPath(import.meta.url), "--supervised-desktop", kind, ...args]);
    if (code !== 0) throw new Error(`supervised desktop build exited (${code})`);
    return;
  }
  const selected = all ? targets : [hostTarget()];
  const buildToken = process.env.BRERA_DESKTOP_BUILD_TOKEN;
  if (buildToken != null && (!/^[A-Za-z0-9._:-]{1,128}$/u.test(buildToken))) {
    throw new Error("BRERA_DESKTOP_BUILD_TOKEN must be 1-128 portable identifier characters");
  }
  const generatorArgs = buildToken == null
    ? settings.generatorArgs
    : [...settings.generatorArgs, "-build-time", buildToken];
  return await withBuildLock(settings, async (signal) => {
    const staging = await mkdtemp(join(settings.buildDir, settings.staging));
    await requireSafePath(staging);
    const stagedHTML = join(staging, settings.stagedHTML);
    const goTmp = join(staging, "go-tmp");
    const goCache = desktopGoCache(staging);
    let preserveStaging = false;
    let preservedStaging = staging;

    try {
      await Promise.all([mkdir(goTmp), ...(goCache.create ? [mkdir(goCache.path, { recursive: true })] : [])]);
      const goEnv = { ...process.env, GOCACHE: goCache.path, GOTMPDIR: goTmp, GOWORK: "off" };
      await run("go", ["run", "./cmd/brera-gen", ...generatorArgs, "-out", stagedHTML], goEnv, signal);
      const moduleDir = join(staging, "module");
      await mkdir(moduleDir);
      await Promise.all([
        copyFile(join(root, "go.mod"), join(moduleDir, "go.mod")),
        copyFile(join(root, "go.sum"), join(moduleDir, "go.sum")),
        copyFile(settings.sourceMain, join(moduleDir, basename(settings.sourceMain))),
        copyFile(stagedHTML, join(moduleDir, settings.embeddedHTML)),
        cp(join(root, "internal"), join(moduleDir, "internal"), { recursive: true }),
      ]);

      const artifacts = selected.map(([goos, goarch]) => {
        const extension = goos === "windows" ? ".exe" : "";
        const name = all ? `${settings.allName}-${goos}-${goarch}${extension}` : `${settings.binary}${extension}`;
        return { goos, goarch, name, staged: join(staging, name), output: join(settings.outputDir, name) };
      });

      for (const { goos, goarch, staged } of artifacts) {
        const env = desktopGoBuildEnvironment(goEnv, goos, goarch);
        const ldflags = ["-s", "-w"];
        if (goos === "windows") ldflags.push("-H=windowsgui");
        await run("go", ["build", "-trimpath", "-buildvcs=false", "-tags", settings.tag, "-ldflags=" + ldflags.join(" "), "-o", staged, "."], env, signal, moduleDir);
      }

      const lockController = new AbortController();
      const runtimeLock = await acquireKernelBuildLock(join(root, "build/runtime/.build-lock"), { signal, onLoss: (error) => lockController.abort(error) });
      try {
        await publishDesktop({ artifacts, outputDir: settings.outputDir, stagedHTML, outputHTML: settings.outputHTML, signal: AbortSignal.any([signal, lockController.signal]), journalDir: settings.buildDir, recoverySettings: settings });
        runtimeLock.assertOwned();
      } finally {
        await runtimeLock();
      }
    } catch (error) {
      if (error?.desktopProcessTreeUndrained) {
        preserveStaging = true;
        try {
          await writeFile(
            join(preservedStaging, undrainedStagingMarker),
            `${JSON.stringify({ pid: process.pid, childPid: error.desktopProcessPid ?? null, createdAt: Date.now() })}\n`,
            { flag: "wx" },
          );
        } catch (markerError) {
          const quarantine = join(settings.buildDir, `.desktop-undrained-${randomUUID()}`);
          try {
            await safeRename(preservedStaging, quarantine);
            preservedStaging = quarantine;
          } catch (quarantineError) {
            error.message = `${error.message}; could not mark preserved staging: ${markerError.message}; quarantine failed: ${quarantineError.message}`;
          }
        }
        error.message = `${error.message}; staging preserved at ${preservedStaging}`;
      }
      throw error;
    } finally {
      if (!preserveStaging) await safeRemove(staging, { recursive: true, force: true });
    }
  });
}

async function isDesktopBuildMain() {
  const entry = process.argv[1];
  if (!entry || !process.argv.includes("--supervised-desktop")) return false;
  try { return await realpath(entry) === await realpath(fileURLToPath(import.meta.url)); } catch { return false; }
}

export { buildDesktop, desktopGoBuildEnvironment, desktopGoCache, publishDesktop, targets as desktopTargets, terminateWindowsTree, withBuildLock, recoverOrphans, recoverTransactions, run as runDesktopCommand };

if (await isDesktopBuildMain()) {
  const index = process.argv.indexOf("--supervised-desktop");
  await buildDesktop(process.argv[index + 1], process.argv.slice(index + 2));
}
