import { createHash, randomUUID } from "node:crypto";
import { constants } from "node:fs";
import {
  lstat,
  mkdir,
  open,
  copyFile,
  link,
  readFile,
  readdir,
  realpath,
  rename,
  rm,
  writeFile,
} from "node:fs/promises";
import { basename, dirname, join, resolve } from "node:path";
import { syncDirectory, syncFile } from "./process-files.mjs";
import { acquireKernelBuildLock } from "./kernel-build-lock.mjs";

const transactionPrefix = ".brera-generator-transaction-";
const transactionPattern = new RegExp(`^${transactionPrefix}[0-9a-f-]+\\.json$`, "iu");
const transactionTempPattern = new RegExp(`^.*${transactionPrefix}[0-9a-f-]+(?:\\.json\\.[0-9a-f-]+)?\\.(?:tmp|bak)$`, "iu");
const lockName = ".brera-generator-output.lock";
const defaultTransactionDir = resolve(import.meta.dirname, "..", "build", "generators");
const lockLeaseMs = 15 * 60 * 1000;
const lockMalformedGraceMs = 1_000;
const rollbackLockTimeoutMs = 30_000;

const digest = (value) => createHash("sha256").update(value).digest("hex");

const digestFile = async (path) => {
  const handle = await open(path, "r");
  const hash = createHash("sha256");
  const buffer = Buffer.allocUnsafe(1024 * 1024);
  try {
    while (true) {
      const { bytesRead } = await handle.read(buffer, 0, buffer.length, null);
      if (bytesRead === 0) break;
      hash.update(buffer.subarray(0, bytesRead));
    }
  } finally {
    await handle.close();
  }
  return hash.digest("hex");
};

const matchesDigest = async (path, expected) => {
  try {
    return await digestFile(path) === expected;
  } catch {
    return false;
  }
};

const validDigest = (value) => typeof value === "string" && /^[0-9a-f]{64}$/u.test(value);

const validateBackup = async (entry) => {
  const backup = await lstat(entry.backup).catch(() => null);
  if (!backup?.isFile() || backup.isSymbolicLink()
    || !entry.hadOutput
    || !validDigest(entry.originalDigest)
    || await digestFile(entry.backup).catch(() => null) !== entry.originalDigest) {
    throw new Error(`generator backup digest requires manual recovery: ${entry.backup}`);
  }
};

const writeJournal = async (path, state, syncFileFn, renameFile, syncDirectoryFn) => {
  const temporary = `${path}.${randomUUID()}.tmp`;
  const serialized = state.version === 2 ? {
    ...state,
    entries: state.entries.map((entry) => ({
      ...entry,
      output: basename(entry.output),
      temporary: entry.temporary === null ? null : basename(entry.temporary),
      backup: basename(entry.backup),
      sourcePath: null,
    })),
  } : state;
  let published = false;
  try {
    await writeFile(temporary, `${JSON.stringify(serialized)}\n`, { flag: "wx", mode: 0o600 });
    await syncFileFn(temporary);
    await renameFile(temporary, path);
    published = true;
    await syncDirectoryFn(dirname(path));
  } finally {
    if (!published) await removeIfPresent(temporary);
  }
};

const removeIfPresent = async (path) => {
  if (path == null) return;
  await rm(path, { force: true });
};

async function validateRestored(entry) {
  const output = await lstat(entry.output).catch(() => null);
  const backup = await lstat(entry.backup).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
  if (!output?.isFile() || output.isSymbolicLink()) {
    throw new Error(`generator restored output changed; manual recovery required: ${entry.output}`);
  }
  if (backup) {
    await validateBackup(entry);
    const [current, confirmedBackup] = await Promise.all([lstat(entry.output), lstat(entry.backup)]);
    if (!sameFile(output, backup) || !sameFile(output, current)
      || !sameFile(backup, confirmedBackup) || !sameFile(current, confirmedBackup)) {
      throw new Error(`generator restored output changed; manual recovery required: ${entry.output}`);
    }
  } else {
    if (!validDigest(entry.originalDigest) || !await matchesDigest(entry.output, entry.originalDigest)) {
      throw new Error(`generator restored output changed; manual recovery required: ${entry.output}`);
    }
    const current = await lstat(entry.output).catch(() => null);
    if (!current?.isFile() || current.isSymbolicLink() || (output.ino > 0 && !sameFile(current, output))) {
      throw new Error(`generator restored output changed; manual recovery required: ${entry.output}`);
    }
  }
}

async function restoreBackup(entry, linkFile, syncDirectoryFn, retainBackup = false) {
  try {
    await linkFile(entry.backup, entry.output);
  } catch (error) {
    if (error?.code === "EEXIST") {
      throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`, { cause: error });
    }
    throw error;
  }
  await syncDirectoryFn(dirname(entry.output));
  if (retainBackup) return;
  await validateRestored(entry);
  await removeIfPresent(entry.backup);
  await syncDirectoryFn(dirname(entry.output));
}

const sleep = (milliseconds) => new Promise((resolve) => setTimeout(resolve, milliseconds));

const sameFile = (left, right) => left.ino > 0 && left.dev === right.dev && left.ino === right.ino;

async function ensureTransactionDir(transactionDir, scoped) {
  await mkdir(transactionDir, { recursive: true, mode: 0o700 });
  if (scoped) {
    const info = await lstat(transactionDir);
    if (!info.isDirectory() || info.isSymbolicLink()) {
      throw new Error(`invalid generator transaction directory: ${transactionDir}`);
    }
  }
}

async function acquireGeneratorOutputLock(transactionDir, options = {}) {
  const path = join(transactionDir, lockName);
  await ensureTransactionDir(transactionDir, options.relativeJournalPaths);
  const token = randomUUID();
  const controller = new AbortController();
  const signal = options.signal ? AbortSignal.any([options.signal, controller.signal]) : controller.signal;
  const releaseKernel = await acquireKernelBuildLock(path, {
    token,
    signal,
    onLoss: (error) => {
      controller.abort(error);
      options.onLockFailure?.(error);
    },
  });
  const heartbeat = setInterval(() => void options.beforeHeartbeat?.(path), Math.max(1_000, Math.floor((options.lockLeaseMs ?? lockLeaseMs) / 3)));
  heartbeat.unref?.();
  const release = async () => {
    clearInterval(heartbeat);
    try {
      await options.beforeReleaseMutation?.(path);
    } finally {
      await releaseKernel();
    }
  };
  release.signal = signal;
  release.assertOwned = releaseKernel.assertOwned;
  return release;
}

async function withGeneratorOutputLock(transactionDir, options, action) {
  const release = await acquireGeneratorOutputLock(transactionDir, options);
  try {
    return await action(release);
  } finally {
    await release();
  }
}

async function recoverGeneratorTransaction(path, options = {}) {
  const renameFile = options.renameFile ?? rename;
  const linkFile = options.linkFile ?? link;
  const syncFileFn = options.syncFile ?? syncFile;
  const syncDirectoryFn = options.syncDirectory ?? syncDirectory;
  let state;
  try {
    if (options.relativeJournalPaths) {
      const info = await lstat(path);
      if (!info.isFile() || info.isSymbolicLink()) throw new Error("journal is not a regular file");
      const file = await open(path, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0));
      try {
        const opened = await file.stat();
        if (!opened.isFile() || (info.ino > 0 && !sameFile(info, opened))) throw new Error("journal changed while opening");
        state = JSON.parse(await file.readFile("utf8"));
      } finally {
        await file.close();
      }
    } else {
      state = JSON.parse(await readFile(path, "utf8"));
    }
  } catch (error) {
    if (error?.code === "ENOENT") return;
    throw new Error(`invalid generator transaction requires manual recovery: ${path}`, { cause: error });
  }
  if ((options.relativeJournalPaths ? state?.version !== 2 : ![1, 2].includes(state?.version))
    || !["preparing", "publishing", "committed"].includes(state.phase) || !Array.isArray(state.entries)) {
    throw new Error(`invalid generator transaction requires manual recovery: ${path}`);
  }
  if (state.version === 2) {
    const root = dirname(dirname(path));
    if (typeof state.id !== "string" || !/^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/iu.test(state.id)
      || basename(path) !== `${transactionPrefix}${state.id}.json` || state.entries.length === 0) {
      throw new Error(`invalid generator transaction requires manual recovery: ${path}`);
    }
    const seen = new Set();
    for (const entry of state.entries) {
      const name = typeof entry?.output === "string" && process.platform === "win32" ? entry.output.toLowerCase() : entry?.output;
      if (typeof entry?.output !== "string" || basename(entry.output) !== entry.output || entry.output === "." || entry.output === ".."
        || typeof entry.remove !== "boolean" || seen.has(name)
        || (options.relativeJournalPaths && !options.allowedOutputs?.has(name))
        || entry.backup !== `${entry.output}.${transactionPrefix}${state.id}.bak`
        || entry.temporary !== (entry.remove ? null : `${entry.output}.${transactionPrefix}${state.id}.tmp`)) {
        throw new Error(`invalid generator transaction requires manual recovery: ${path}`);
      }
      seen.add(name);
      entry.output = join(root, entry.output);
      entry.backup = join(root, entry.backup);
      if (entry.temporary !== null) entry.temporary = join(root, entry.temporary);
    }
  }
  if (state.phase === "committed") {
    const missing = [];
    const restored = [];
    let committedOutput = false;
    for (const entry of state.entries) {
      const backupExists = await lstat(entry.backup).then(() => true, (error) => error?.code === "ENOENT" ? false : Promise.reject(error));
      if (backupExists) await validateBackup(entry);
      if (entry.remove) {
        const output = await lstat(entry.output).then((value) => value, (error) => error?.code === "ENOENT" ? null : Promise.reject(error));
        if (output) throw new Error(`generator committed publication conflict requires manual recovery: ${entry.output}`);
        if (entry.hadOutput) committedOutput = true;
        continue;
      }
      const output = await lstat(entry.output).then((value) => value, (error) => error?.code === "ENOENT" ? null : Promise.reject(error));
      if (output && (!output.isFile() || output.isSymbolicLink())) {
        throw new Error(`generator committed publication conflict requires manual recovery: ${entry.output}`);
      }
      const outputExists = output != null;
      if (!outputExists && backupExists) {
        missing.push(entry);
      } else if (entry.fallbackRestorePending === true && backupExists && outputExists
        && sameFile(output, await lstat(entry.backup))) {
        restored.push(entry);
      } else if (entry.fallbackRestorePending === true && !backupExists && outputExists
        && validDigest(entry.originalDigest) && await matchesDigest(entry.output, entry.originalDigest)) {
        restored.push(entry);
        continue;
      } else if (!outputExists || !await matchesDigest(entry.output, entry.digest)) {
        throw new Error(`generator committed publication conflict requires manual recovery: ${entry.output}`);
      } else {
        committedOutput = true;
      }
    }
    if ((missing.length > 0 || restored.length > 0) && committedOutput) {
      throw new Error(`generator mixed publication requires manual recovery: ${path}`);
    }
    for (const entry of missing) {
      entry.fallbackRestorePending = true;
      await writeJournal(path, state, syncFileFn, renameFile, syncDirectoryFn);
      await restoreBackup(entry, linkFile, syncDirectoryFn, true);
    }
    const recovered = new Set([...missing, ...restored]);
    for (const entry of recovered) await validateRestored(entry);
    for (const entry of state.entries) {
      if (recovered.has(entry)) await validateRestored(entry);
      await removeIfPresent(entry.backup);
      await removeIfPresent(entry.temporary);
      await syncDirectoryFn(dirname(entry.output));
    }
    await removeIfPresent(path);
    await syncDirectoryFn(dirname(path));
    return;
  }
  if (state.phase === "preparing") {
    for (const entry of state.entries) {
      await removeIfPresent(entry.temporary);
      if (!entry.hadOutput && !entry.backedUp) await removeIfPresent(entry.backup);
    }
    await removeIfPresent(path);
    await syncDirectoryFn(dirname(path));
    return;
  }
  const plans = [];
  for (const entry of state.entries) {
    const output = await lstat(entry.output).then((value) => value, (error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (output && (!output.isFile() || output.isSymbolicLink())) {
      throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
    }
    const outputExists = output != null;
    const backupExists = await lstat(entry.backup).then(() => true, (error) => error?.code === "ENOENT" ? false : Promise.reject(error));
    if (backupExists) await validateBackup(entry);
    if (entry.hadOutput && !backupExists) {
      const originalMatches = outputExists && (validDigest(entry.originalDigest)
        ? await matchesDigest(entry.output, entry.originalDigest)
        : !entry.backedUp && !entry.published);
      if (!originalMatches) throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
      plans.push({ entry, preserve: true });
      continue;
    }
    if (entry.restorePending && backupExists && outputExists
      && sameFile(output, await lstat(entry.backup))) {
      plans.push({ entry, restoreLinked: true });
      continue;
    }
    if (entry.concurrentEdit) {
      if (!backupExists) throw new Error(`generator concurrent edit requires manual recovery: ${entry.output}`);
      let removePublished = false;
      if (outputExists && !sameFile(output, await lstat(entry.backup))) {
        const temporary = entry.temporary && await lstat(entry.temporary).catch(() => null);
        if (!temporary || !sameFile(output, temporary) || !await matchesDigest(entry.output, entry.digest)) {
          throw new Error(`generator concurrent edit requires manual recovery: ${entry.output}`);
        }
        removePublished = true;
      }
      plans.push({ entry, outputExists, backupExists, removePublished });
      continue;
    }
    if (entry.remove) {
      if (outputExists && backupExists || outputExists && (entry.backedUp || entry.published)) {
        throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
      }
      plans.push({ entry, outputExists, backupExists, outputMatches: false, output });
      continue;
    }
    const outputMatches = outputExists && await matchesDigest(entry.output, entry.digest);
    if (!entry.published && outputExists) {
      const temporary = await lstat(entry.temporary).then((value) => value, (error) => error?.code === "ENOENT" ? null : Promise.reject(error));
      if (!temporary || !sameFile(output, temporary)) {
        if (entry.hadOutput || backupExists) throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
        plans.push({ entry, preserve: true });
        continue;
      }
    }
    if (outputExists && backupExists && !outputMatches) throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
    if (entry.published && outputExists && !outputMatches) throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
    plans.push({ entry, outputExists, backupExists, outputMatches, output });
  }
  for (const { entry, outputExists, backupExists, outputMatches, preserve, removePublished, restoreLinked, output } of [...plans].reverse()) {
    if (preserve) {
      if (entry.hadOutput && validDigest(entry.originalDigest)) await validateRestored(entry);
      await removeIfPresent(entry.temporary);
      await syncDirectoryFn(dirname(entry.output));
      continue;
    }
    if (restoreLinked) {
      await syncDirectoryFn(dirname(entry.output));
      await validateRestored(entry);
      await removeIfPresent(entry.backup);
      await removeIfPresent(entry.temporary);
      await syncDirectoryFn(dirname(entry.output));
      continue;
    }
    if (entry.concurrentEdit) {
      if (!backupExists) throw new Error(`generator concurrent edit requires manual recovery: ${entry.output}`);
      if (removePublished) {
        const [output, temporary] = await Promise.all([
          lstat(entry.output).catch(() => null),
          lstat(entry.temporary).catch(() => null),
        ]);
        if (!output?.isFile() || output.isSymbolicLink() || !temporary
          || !sameFile(output, temporary) || !await matchesDigest(entry.output, entry.digest)) {
          throw new Error(`generator concurrent edit requires manual recovery: ${entry.output}`);
        }
        const confirmed = await lstat(entry.output).catch(() => null);
        if (!confirmed || !sameFile(confirmed, temporary)) {
          throw new Error(`generator concurrent edit requires manual recovery: ${entry.output}`);
        }
        await removeIfPresent(entry.output);
      }
      if (!outputExists || removePublished) await linkFile(entry.backup, entry.output);
      else {
        const [output, backup] = await Promise.all([lstat(entry.output), lstat(entry.backup)]);
        if (!sameFile(output, backup)) throw new Error(`generator concurrent edit requires manual recovery: ${entry.output}`);
      }
      await syncDirectoryFn(dirname(entry.output));
      await validateRestored(entry);
      await removeIfPresent(entry.backup);
      await removeIfPresent(entry.temporary);
      await syncDirectoryFn(dirname(entry.output));
      continue;
    }
    if (entry.remove) {
      if (outputExists && !backupExists) {
        throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
      }
      if (backupExists) {
        entry.restorePending = true;
        await writeJournal(path, state, syncFileFn, renameFile, syncDirectoryFn);
        await restoreBackup(entry, linkFile, syncDirectoryFn);
      }
      await removeIfPresent(entry.temporary);
      await syncDirectoryFn(dirname(entry.output));
      continue;
    }
    if (outputMatches && outputExists) {
      const current = await lstat(entry.output).catch(() => null);
      if (!current?.isFile() || current.isSymbolicLink()
        || (output.ino > 0 && !sameFile(current, output))
        || !await matchesDigest(entry.output, entry.digest)) {
        throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
      }
      const confirmed = await lstat(entry.output).catch(() => null);
      if (!confirmed?.isFile() || confirmed.isSymbolicLink()
        || (current.ino > 0 && !sameFile(confirmed, current))) {
        throw new Error(`generator transaction conflict requires manual recovery: ${entry.output}`);
      }
      await removeIfPresent(entry.output);
    }
    if (backupExists) {
      entry.restorePending = true;
      await writeJournal(path, state, syncFileFn, renameFile, syncDirectoryFn);
      await restoreBackup(entry, linkFile, syncDirectoryFn);
    }
    await removeIfPresent(entry.temporary);
    await syncDirectoryFn(dirname(entry.output));
  }
  await removeIfPresent(path);
  await syncDirectoryFn(dirname(path));
}

async function recoverGeneratorTransactionsUnlocked(transactionDir, options = {}) {
  const names = await readdir(transactionDir);
  for (const name of names) {
    if (transactionPattern.test(name)) await recoverGeneratorTransaction(join(transactionDir, name), options);
  }
  for (const name of names) {
    if (!name.startsWith(transactionPrefix) || !name.includes(".json.") || !transactionTempPattern.test(name)) continue;
    const path = join(transactionDir, name);
    const entry = await lstat(path).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (entry?.isFile() && !entry.isSymbolicLink()) await removeIfPresent(path);
  }
}

async function recoverGeneratorTransactions(transactionDir = defaultTransactionDir, options = {}) {
  await ensureTransactionDir(transactionDir, options.relativeJournalPaths);
  return await withGeneratorOutputLock(transactionDir, options, async () => await recoverGeneratorTransactionsUnlocked(transactionDir, options));
}

async function recoverLegacyTransactions(transactionDir, outputs, options) {
  const present = await lstat(transactionDir).then(() => true, (error) => error?.code === "ENOENT" ? false : Promise.reject(error));
  if (!present) return;
  await withGeneratorOutputLock(transactionDir, { ...options, relativeJournalPaths: false }, async () => {
    for (const name of await readdir(transactionDir)) {
      if (!transactionPattern.test(name)) continue;
      const path = join(transactionDir, name);
      let state;
      try {
        state = JSON.parse(await readFile(path, "utf8"));
      } catch {
        continue;
      }
      if (state?.version !== 1 || !Array.isArray(state.entries)) continue;
      let matches = false;
      let unrelated = false;
      for (const entry of state.entries) {
        if (typeof entry?.output !== "string") {
          unrelated = true;
          continue;
        }
        const output = resolve(entry.output);
        let parent;
        try {
          parent = await realpath(dirname(output));
        } catch (error) {
          if (error?.code === "ENOENT") parent = dirname(output);
          else if (!outputs.has(process.platform === "win32" ? output.toLowerCase() : output)) {
            unrelated = true;
            continue;
          } else {
            throw error;
          }
        }
        const key = join(parent, basename(output));
        if (outputs.has(process.platform === "win32" ? key.toLowerCase() : key)) matches = true;
        else unrelated = true;
      }
      if (matches && unrelated) throw new Error(`generator transaction contains unrelated outputs; manual recovery required: ${path}`);
      if (matches) await recoverGeneratorTransaction(path, { ...options, relativeJournalPaths: false });
    }
  });
}

async function publishGeneratedFiles(files, options = {}) {
  const removePaths = options.removePaths ?? [];
  if (!Array.isArray(files) || !Array.isArray(removePaths) || files.length === 0 && removePaths.length === 0) {
    throw new TypeError("generated files or remove paths must be non-empty");
  }
  const transactionDir = resolve(options.transactionDir ?? defaultTransactionDir);
  const renameFile = options.renameFile ?? rename;
  const linkFile = options.linkFile ?? link;
  const copyFileFn = options.copyFile ?? copyFile;
  const syncFileFn = options.syncFile ?? syncFile;
  const syncDirectoryFn = options.syncDirectory ?? syncDirectory;
  const entries = removePaths.map((path) => ({
    output: resolve(path),
    content: null,
    sourcePath: null,
    remove: true,
  })).concat(files.map((file) => ({
    output: resolve(file.path),
    content: file.content,
    sourcePath: file.sourcePath == null ? null : resolve(file.sourcePath),
    remove: false,
  })));
  const outputs = new Set();
  const outputFiles = [];
  const legacyOutputs = new Set();
  for (const entry of entries) {
    const outputName = entry.output.slice(Math.max(entry.output.lastIndexOf("/"), entry.output.lastIndexOf("\\")) + 1);
    if (outputName === lockName || outputName === `${lockName}.guard` || outputName.startsWith(transactionPrefix)) {
      throw new Error(`generated output uses reserved publisher namespace: ${entry.output}`);
    }
    const parent = await realpath(dirname(entry.output)).catch((error) => error?.code === "ENOENT" ? resolve(dirname(entry.output)) : Promise.reject(error));
    if (options.relativeJournalPaths && parent !== dirname(transactionDir)) {
      throw new Error(`relative generator journal requires outputs next to its directory: ${entry.output}`);
    }
    const leaf = basename(entry.output);
    const canonical = `${process.platform === "win32" ? parent.toLowerCase() : parent}\0${process.platform === "win32" ? leaf.toLowerCase() : leaf}`;
    const legacyOutput = join(parent, leaf);
    legacyOutputs.add(process.platform === "win32" ? legacyOutput.toLowerCase() : legacyOutput);
    const existing = await lstat(entry.output).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    const inode = existing && !existing.isSymbolicLink() ? `${existing.dev}:${existing.ino}` : null;
    if (outputs.has(canonical) || inode != null && outputFiles.includes(inode)) throw new Error(`duplicate generated output: ${entry.output}`);
    outputs.add(canonical);
    if (inode != null) outputFiles.push(inode);
  }
  await ensureTransactionDir(transactionDir, options.relativeJournalPaths);
  const allowedOutputs = new Set(entries.map(({ output }) => {
    const name = basename(output);
    return process.platform === "win32" ? name.toLowerCase() : name;
  }));
  const id = randomUUID();
  const digests = [];
  for (const entry of entries) {
    digests.push(entry.remove ? null : entry.sourcePath ? await digestFile(entry.sourcePath) : digest(entry.content));
  }
  const state = {
    version: options.relativeJournalPaths ? 2 : 1,
    id,
    phase: "preparing",
    entries: entries.map((entry, index) => ({
      output: entry.output,
      temporary: entry.remove ? null : `${entry.output}.${transactionPrefix}${id}.tmp`,
      backup: `${entry.output}.${transactionPrefix}${id}.bak`,
      sourcePath: entry.sourcePath,
      remove: entry.remove,
      digest: digests[index],
      hadOutput: false,
      originalDigest: null,
      backedUp: false,
      published: false,
    })),
  };
  const journal = join(transactionDir, `${transactionPrefix}${id}.json`);
  try {
    await withGeneratorOutputLock(transactionDir, options, async (lock) => {
      const assertOwned = () => {
        if (lock.signal?.aborted) throw lock.signal.reason instanceof Error ? lock.signal.reason : new Error(String(lock.signal.reason ?? "build lock ownership lost"));
        lock.assertOwned?.();
      };
      assertOwned();
      const legacyDir = options.legacyTransactionDir == null ? null : resolve(options.legacyTransactionDir);
      if (legacyDir && legacyDir !== transactionDir) {
        await recoverLegacyTransactions(legacyDir, legacyOutputs, options);
      }
      assertOwned();
      await recoverGeneratorTransactionsUnlocked(transactionDir, {
        ...options,
        allowedOutputs,
      });
      for (const directory of new Set(entries.map(({ output }) => dirname(output)))) {
        const names = await readdir(directory).catch((error) => error?.code === "ENOENT" ? [] : Promise.reject(error));
        const orphan = names.find((name) => transactionTempPattern.test(name) && entries.some(({ output }) => name.startsWith(`${basename(output)}.${transactionPrefix}`)));
        if (orphan) throw new Error(`generator output has an unresolved transaction; recover it using its original generator workspace: ${join(directory, orphan)}`);
      }
      assertOwned();
      await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
    for (const [index, entry] of entries.entries()) {
      if (entry.remove) continue;
      assertOwned();
      await mkdir(dirname(entry.output), { recursive: true });
      if (entry.sourcePath) {
        assertOwned();
        await copyFileFn(entry.sourcePath, state.entries[index].temporary);
      } else {
        assertOwned();
        await writeFile(state.entries[index].temporary, entry.content, { flag: "wx" });
      }
      if (entry.sourcePath && await digestFile(state.entries[index].temporary) !== state.entries[index].digest) {
        throw new Error(`pre-staged generated source changed while copying: ${entry.sourcePath}`);
      }
      assertOwned();
      await syncFileFn(state.entries[index].temporary);
    }
    for (const entry of state.entries) {
      const existing = await lstat(entry.output).then((value) => value, (error) => error?.code === "ENOENT" ? null : Promise.reject(error));
      if (existing !== null) {
        if (!existing.isFile() || existing.isSymbolicLink()) throw new Error(`generated output is not a regular file: ${entry.output}`);
        entry.hadOutput = true;
        entry.originalDigest = await digestFile(entry.output);
      }
    }
    state.phase = "publishing";
    assertOwned();
    await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
    for (const entry of state.entries) {
      assertOwned();
      const existing = await lstat(entry.output).then((value) => value, (error) => error?.code === "ENOENT" ? null : Promise.reject(error));
      if (existing !== null) {
        if (!entry.hadOutput || !existing.isFile() || existing.isSymbolicLink() || await digestFile(entry.output) !== entry.originalDigest) {
          throw new Error(`generated output changed during publication: ${entry.output}`);
        }
        assertOwned();
        await renameFile(entry.output, entry.backup);
        entry.backedUp = true;
        const backup = await lstat(entry.backup);
        const actualDigest = backup.isFile() && !backup.isSymbolicLink() ? await digestFile(entry.backup) : null;
        if (actualDigest !== entry.originalDigest) {
          if (actualDigest === null) throw new Error(`generated output changed during publication: ${entry.output}`);
          entry.originalDigest = actualDigest;
          entry.concurrentEdit = true;
          await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
          throw new Error(`generated output changed during publication: ${entry.output}`);
        }
      } else if (entry.hadOutput) {
        throw new Error(`generated output disappeared during publication: ${entry.output}`);
      }
      assertOwned();
      await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
      if (entry.remove) {
        entry.published = true;
        assertOwned();
        await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
        assertOwned();
        await syncDirectoryFn(dirname(entry.output));
        continue;
      }
      assertOwned();
      await linkFile(entry.temporary, entry.output);
      entry.published = true;
      assertOwned();
      await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
      assertOwned();
      await syncDirectoryFn(dirname(entry.output));
    }
    for (const entry of state.entries) {
      if (!entry.backedUp) continue;
      const actualDigest = await digestFile(entry.backup);
      if (actualDigest === entry.originalDigest) continue;
      entry.originalDigest = actualDigest;
      entry.concurrentEdit = true;
      await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
      throw new Error(`generated output changed during publication: ${entry.output}`);
    }
    state.phase = "committed";
    assertOwned();
    await writeJournal(journal, state, syncFileFn, renameFile, syncDirectoryFn);
    for (const entry of state.entries) {
      assertOwned();
      if (entry.backedUp) await validateBackup(entry);
      await removeIfPresent(entry.backup);
      await removeIfPresent(entry.temporary);
      assertOwned();
      await syncDirectoryFn(dirname(entry.output));
    }
    assertOwned();
    await removeIfPresent(journal);
    assertOwned();
    await syncDirectoryFn(transactionDir);
    });
  } catch (error) {
    try {
      if (await lstat(journal).then(() => true, (cause) => cause?.code === "ENOENT" ? false : Promise.reject(cause))) {
        await withGeneratorOutputLock(transactionDir, { ...options, signal: AbortSignal.timeout(rollbackLockTimeoutMs) }, async (lock) => {
          lock.assertOwned?.();
          return await recoverGeneratorTransaction(journal, { ...options, allowedOutputs });
        });
      } else {
        for (const entry of state.entries) {
          await removeIfPresent(entry.temporary);
        }
      }
    } catch (recoveryError) {
      throw new AggregateError([error, recoveryError], "generated output publication and rollback failed", { cause: error });
    }
    throw error;
  }
}

export { acquireGeneratorOutputLock, publishGeneratedFiles, recoverGeneratorTransaction, recoverGeneratorTransactions };
