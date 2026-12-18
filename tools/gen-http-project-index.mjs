import { createHash, randomUUID } from "node:crypto";
import { constants, createWriteStream } from "node:fs";
import { lstat, mkdir, open, readdir, readFile, realpath, rm, writeFile } from "node:fs/promises";
import { isAbsolute, resolve, relative, sep } from "node:path";
import { hostname } from "node:os";
import { finished } from "node:stream/promises";

import { encode } from "@msgpack/msgpack";
import { publishGeneratedFiles } from "./generator-output.mjs";
import { loadProjectIndexScanPolicy } from "./project-index-scan-policy.mjs";
import { ownerStatus, portableProcessStartTime, processIsRunning, processScope } from "./process-files.mjs";

const root = await realpath(resolve(process.argv[2] ?? "."));
const output = resolve(root, ".brera-project.json");
const packOutput = resolve(root, ".brera-project.msgpack");
const MAX_PACK_BYTES = 64 * 1024 * 1024;
const skipped = new Set([".git", ".svn", "node_modules", "sav", ".brera-generator"]);
const files = [];
const identities = new Map();
const symbolicLinks = [];
const filenameDecoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
let standard = false;
let recursive = false;
let scanPolicy;
let scanIncludesFile;
let isProjectExtensionPath;
let isProjectFile;
let isRuntimeConfigFile;
let selectedConfigFiles;
let maxProjectFiles;

const transactionDir = resolve(root, ".brera-generator");
const sourceStageDir = resolve(transactionDir, ".source-staging");
const stagedPack = resolve(sourceStageDir, `.brera-generator-source-${randomUUID()}.tmp`);
const cancellation = new AbortController();
const interrupt = () => { process.exitCode = 130; cancellation.abort(new Error("project index generation interrupted")); };
const terminate = () => { process.exitCode = 143; cancellation.abort(new Error("project index generation terminated")); };
process.once("SIGINT", interrupt);
process.once("SIGTERM", terminate);
let packBytes = 0;
let completed = false;
let projectFiles;
let ownsStage = false;
try {
  const entries = await listDirectory(root);
  standard = entries.some(({ entry, name }) => entry.isDirectory() && /^(?:erb|csv)$/i.test(name));
  const debugListings = new Map();
  await mkdir(transactionDir, { recursive: true, mode: 0o700 });
  const transactionInfo = await lstat(transactionDir);
  if (!transactionInfo.isDirectory() || transactionInfo.isSymbolicLink()) throw new Error(`invalid generator transaction directory: ${transactionDir}`);
  await mkdir(sourceStageDir, { mode: 0o700 }).catch((error) => { if (error?.code !== "EEXIST") throw error; });
  const sourceStageInfo = await lstat(sourceStageDir);
  if (!sourceStageInfo.isDirectory() || sourceStageInfo.isSymbolicLink() ||
      process.platform !== "win32" && (sourceStageInfo.mode & 0o077) !== 0) throw new Error(`invalid source staging directory: ${sourceStageDir}`);
  await cleanupSourceStages();
  scanPolicy = await readScanPolicy(entries, debugListings, cancellation.signal);
  recursive = scanPolicy.searchSubdirectory;
  await walk(root, entries, debugListings, cancellation.signal);
  for (const path of symbolicLinks) {
    if (isProjectCandidate(path) || /^(?:erb|csv)$/i.test(path)) throw symbolicSource(path);
  }
  const discovered = files.filter(isProjectCandidate);
  projectFiles = standard
    ? discovered.filter((path) => !isDebugConfig(path)).concat(discovered.filter(isDebugConfig))
    : discovered;
  if (projectFiles.length > maxProjectFiles) throw new Error(`project has more than ${maxProjectFiles} files; remove generated files or split the project`);
  packBytes = await estimateProjectPackBytes(root, projectFiles, cancellation.signal);
  const generated = [
    { path: output, content: `${JSON.stringify({ version: 1, files: projectFiles })}\n` },
  ];
  if (packBytes <= MAX_PACK_BYTES) {
    await writeSourceOwner(stagedPack);
    ownsStage = true;
    await writeProjectPack(stagedPack, root, projectFiles, cancellation.signal);
    generated.push({ path: packOutput, sourcePath: stagedPack });
  }
  await publishGeneratedFiles(generated, {
    removePaths: packBytes <= MAX_PACK_BYTES ? [] : [packOutput],
    signal: cancellation.signal,
    transactionDir,
    relativeJournalPaths: true,
    legacyTransactionDir: import.meta.dirname ? resolve(import.meta.dirname, "..", "build", "generators") : undefined,
  });
  cancellation.signal.throwIfAborted();
  completed = true;
} catch (error) {
  if (!cancellation.signal.aborted || error !== cancellation.signal.reason) throw error;
  console.error(error.message);
} finally {
  if (ownsStage) {
    await rm(stagedPack, { force: true });
    await rm(`${stagedPack}.owner`, { force: true });
  }
  process.off("SIGINT", interrupt);
  process.off("SIGTERM", terminate);
}
if (completed) console.log(
  `${files.length} scanned, ${projectFiles.length} indexed${packBytes <= MAX_PACK_BYTES ? " and packed" : " (pack omitted: over 64 MiB)"} -> ${output}`,
);

async function listDirectory(directory) {
  const entries = await readdir(directory, { encoding: "buffer", withFileTypes: true });
  return entries.map((entry) => {
    try {
      return { entry, name: filenameDecoder.decode(entry.name), invalidUtf8: false };
    } catch {
      return { entry, name: entry.name.toString("utf8"), invalidUtf8: true };
    }
  }).sort((left, right) => left.name < right.name ? -1 : left.name > right.name ? 1 : 0);
}

async function writeSourceOwner(path) {
  const owner = {
    pid: process.pid,
    startTime: await portableProcessStartTime(process.pid),
    scope: await processScope(),
    host: hostname(),
    platform: process.platform,
  };
  await writeFile(`${path}.owner`, `${JSON.stringify(owner)}\n`, { flag: "wx", mode: 0o600 });
}

async function cleanupSourceStages() {
  const scope = await processScope();
  for (const name of await readdir(sourceStageDir)) {
    if (!/^\.brera-generator-source-[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}\.tmp\.owner$/i.test(name)) continue;
    const ownerPath = resolve(sourceStageDir, name);
    const entry = await lstat(ownerPath).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (!entry?.isFile() || entry.isSymbolicLink() || entry.size > 4096) continue;
    let owner;
    try { owner = JSON.parse(await readFile(ownerPath, "utf8")); } catch { continue; }
    if (!Number.isSafeInteger(owner?.pid) || owner.pid <= 0 || owner.host !== hostname() || owner.platform !== process.platform ||
        typeof owner.startTime !== "string" || !owner.startTime ||
        (process.platform === "linux" ? !scope || owner.scope !== scope : owner.scope !== null)) continue;
    const status = ownerStatus(owner, { actualStartTime: await portableProcessStartTime(owner.pid), running: processIsRunning(owner.pid), currentScope: scope });
    if (status !== "dead" && status !== "mismatch") continue;
    const current = await lstat(ownerPath).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (!current || current.dev !== entry.dev || current.ino !== entry.ino) continue;
    const stagePath = ownerPath.slice(0, -".owner".length);
    const stage = await lstat(stagePath).catch((error) => error?.code === "ENOENT" ? null : Promise.reject(error));
    if (stage && (!stage.isFile() || stage.isSymbolicLink())) continue;
    if (stage) await rm(stagePath, { force: true });
    await rm(ownerPath, { force: true });
  }
}

async function readScanPolicy(entries, debugListings, signal) {
  const paths = entries.filter(({ entry, invalidUtf8 }) =>
    !invalidUtf8 && (entry.isFile() || entry.isSymbolicLink())).map(({ name }) => name);
  const configDirectories = new Set(standard ? ["csv", "debug"] : ["debug"]);
  for (const { entry, name } of entries) {
    if (!entry.isDirectory() || !configDirectories.has(name.toLowerCase())) continue;
    signal.throwIfAborted();
    const path = resolve(root, name);
    await assertContained(path);
    const siblings = await listDirectory(path);
    debugListings.set(path, siblings);
    paths.push(...siblings.filter(({ entry, invalidUtf8 }) =>
      !invalidUtf8 && (entry.isFile() || entry.isSymbolicLink()))
      .map(({ name: file }) => `${name}/${file}`));
  }
  const policyModule = await loadProjectIndexScanPolicy();
  const { runtimeConfigPaths, scanPolicyFromFiles } = policyModule;
  scanIncludesFile = policyModule.scanIncludesFile;
  isProjectExtensionPath = policyModule.isProjectExtensionPath;
  isProjectFile = policyModule.isProjectFile;
  isRuntimeConfigFile = policyModule.isRuntimeConfigFile;
  maxProjectFiles = policyModule.MAX_PROJECT_FILES;
  selectedConfigFiles = new Set(runtimeConfigPaths(paths.filter((path) => !path.includes("\\"))));
  const configs = [];
  for (const name of selectedConfigFiles) {
    signal.throwIfAborted();
    const path = resolve(root, name);
    const info = await lstat(path, { bigint: true });
    if (info.isSymbolicLink()) throw symbolicSource(name);
    if (!info.isFile()) throw changedFile(path);
    const identity = { ...statRevision(info), canonicalPath: await assertContained(path) };
    if (identity.size > MAX_PACK_BYTES) throw new Error(`runtime config exceeds 64 MiB: ${name}`);
    const handle = await openObservedFile(path, identity);
    try {
      let data;
      try {
        data = await handle.readFile({ signal });
      } catch (error) {
        if (signal.aborted && error?.name === "AbortError" && error.cause === signal.reason) throw signal.reason;
        throw error;
      }
      if (!sameFileRevision(identity, await fileRevision(handle))) throw changedFile(path);
      configs.push({ path: name, data });
      identities.set(name, identity);
    } finally {
      await handle.close();
    }
  }
  return scanPolicyFromFiles(configs);
}

async function walk(directory, entries, debugListings, signal) {
  const collectFiles = async () => {
    for (const { entry, name: basename, invalidUtf8 } of entries) {
      signal.throwIfAborted();
      const path = resolve(directory, basename);
      const name = relative(root, path).split(sep).join("/");
      const candidate = isProjectCandidate(name.replaceAll("\\", "_"));
      if (invalidUtf8) {
        if (candidate && (entry.isFile() || entry.isSymbolicLink())) throw invalidFilename(name, entry.name);
        continue;
      }
      if ((entry.isFile() || entry.isSymbolicLink()) && basename.includes("\\") && candidate) {
        throw new Error(`project source filename contains a backslash: ${name}; rename it before generating an index`);
      }
      if (entry.isSymbolicLink()) symbolicLinks.push(name);
      else if (entry.isFile() && path !== output && path !== packOutput) {
        if (isProjectCandidate(name)) {
          const info = await lstat(path, { bigint: true });
          if (!info.isFile()) throw changedFile(path);
          const canonicalPath = await assertContained(path);
          const revision = { ...statRevision(info), canonicalPath };
          const original = identities.get(name);
          if (original && (!sameFileRevision(original, revision) || original.canonicalPath !== canonicalPath)) throw changedFile(path);
          identities.set(name, revision);
        }
        files.push(name);
      }
    }
  };
  if (directory === root) await collectFiles();
  for (const { entry, name, invalidUtf8 } of entries) {
    signal.throwIfAborted();
    if (!entry.isDirectory() || skipped.has(name.toLowerCase()) || directory === root && isProjectExtensionPath(name)) continue;
    if (directory === root && (standard ? !/^(?:erb|csv|debug)$/i.test(name) : !recursive && !/^debug$/i.test(name))) continue;
    if ((standard || !recursive) && /^debug$/i.test(relative(root, directory))) continue;
    const path = resolve(directory, name);
    if (invalidUtf8) throw invalidFilename(relative(root, path), entry.name);
    if (name.includes("\\")) {
      throw new Error(`project source directory contains a backslash: ${relative(root, path)}; rename it before generating an index`);
    }
    await walk(path, debugListings.get(path) ?? await listDirectory(path), debugListings, signal);
  }
  if (directory !== root) await collectFiles();
}

function isProjectCandidate(path) {
  return isProjectFile(path) &&
    (!isRuntimeConfigFile(path) || selectedConfigFiles.has(path)) &&
    (!path.includes("/") || isDebugConfig(path) || (standard ? /^(?:erb|csv)\//i.test(path) : recursive)) &&
    (!scanPolicy || scanIncludesFile(path, scanPolicy, standard));
}

function isDebugConfig(path) {
  return /^debug\/debug\.config$/i.test(path);
}

function symbolicSource(path) {
  return new Error(`project source is a symbolic link: ${path}; replace it with a regular file before generating an index`);
}

function invalidFilename(path, raw) {
  return new Error(`project source name is not valid UTF-8: ${path} (${raw.toString("hex")}); rename it before generating an index`);
}

async function writeProjectPack(path, projectRoot, projectFiles, signal) {
  const stream = createWriteStream(path, { flags: "wx" });
  const completion = finished(stream, { cleanup: true });
  void completion.catch(() => {});
  const closed = new Promise((resolvePromise) => stream.once("close", resolvePromise));
  const abort = () => stream.destroy(signal.reason);
  signal.addEventListener("abort", abort, { once: true });
  const forcedFailure = process.env.BRERA_TEST_PACK_FAILURE;
  if (forcedFailure === "stream") {
    queueMicrotask(() => stream.destroy(new Error("forced pack stream failure")));
  }
  let writeCount = 0;
  let emittedBytes = 0;
  const write = async (chunk) => {
    signal.throwIfAborted();
    if (emittedBytes + chunk.byteLength > MAX_PACK_BYTES) {
      throw new Error("project pack changed while packing: output exceeds 64 MiB");
    }
    emittedBytes += chunk.byteLength;
    if (forcedFailure === "write" && writeCount++ === 0) {
      throw new Error("forced pack write failure");
    }
    await new Promise((resolvePromise, reject) => stream.write(chunk, (error) => error ? reject(error) : resolvePromise()));
  };
  try {
    await write(mapHeader(2));
    await write(encode("version"));
    await write(encode(1));
    await write(encode("files"));
    await write(arrayHeader(projectFiles.length));
    for (const relativePath of projectFiles) {
      await write(mapHeader(2));
      await write(encode("path"));
      await write(encode(relativePath));
      await write(encode("data"));
      await appendFile(write, resolve(projectRoot, relativePath), identities.get(relativePath), signal);
    }
    stream.end();
    await completion;
    await closed;
  } catch (error) {
    stream.destroy();
    try {
      await completion;
    } catch {
    }
    await closed;
    signal.throwIfAborted();
    throw error;
  } finally {
    signal.removeEventListener("abort", abort);
  }
}

async function estimateProjectPackBytes(projectRoot, projectFiles, signal) {
  let total = mapHeader(2).byteLength + encode("version").byteLength + encode(1).byteLength;
  total += encode("files").byteLength + arrayHeader(projectFiles.length).byteLength;
  for (const relativePath of projectFiles) {
    signal.throwIfAborted();
    const path = resolve(projectRoot, relativePath);
    const handle = await openObservedFile(path, identities.get(relativePath));
    let size;
    try {
      size = (await fileRevision(handle)).size;
    } finally {
      await handle.close();
    }
    if (!Number.isSafeInteger(size) || size > 0xffff_ffff) {
      throw new Error(`project file is too large for MessagePack bin32: ${relativePath}`);
    }
    total += mapHeader(2).byteLength;
    total += encode("path").byteLength + encode(relativePath).byteLength;
    total += encode("data").byteLength + binaryHeader(size).byteLength + size;
    if (total > MAX_PACK_BYTES) return total;
  }
  return total;
}

async function appendFile(write, path, identity, signal) {
  const handle = await openObservedFile(path, identity);
  try {
    const before = await fileRevision(handle);
    const { size } = before;
    if (!Number.isSafeInteger(size) || size > 0xffffffff) throw new Error(`project file is too large for MessagePack bin32: ${path}`);
    const buffer = Buffer.allocUnsafe(Math.min(size, 1024 * 1024));
    await write(binaryHeader(size));
    const digest = createHash("sha256");
    let offset = 0;
    while (offset < size) {
      signal.throwIfAborted();
      const { bytesRead } = await handle.read(buffer, 0, Math.min(buffer.length, size - offset), offset);
      if (bytesRead === 0) throw new Error(`project file changed while packing: ${path}`);
      const chunk = buffer.subarray(0, bytesRead);
      digest.update(chunk);
      await write(chunk);
      offset += bytesRead;
    }
    const after = await fileRevision(handle);
    if (!sameFileRevision(before, after)) throw new Error(`project file changed while packing: ${path}`);
    const verified = await verifyFileDigest(path, identity, size, digest.digest("hex"), signal);
    const final = await fileRevision(handle);
    if (!verified || !sameFileRevision(before, final)) {
      throw new Error(`project file changed while packing: ${path}`);
    }
  } finally {
    await handle.close();
  }
}

async function fileRevision(handle) {
  return statRevision(await handle.stat({ bigint: true }));
}

function statRevision(value) {
  return {
    dev: value.dev,
    ino: value.ino,
    size: Number(value.size),
    mtimeNs: value.mtimeNs,
    ctimeNs: value.ctimeNs,
  };
}

function sameFileRevision(left, right) {
  return left.dev === right.dev
    && left.ino === right.ino
    && left.size === right.size
    && left.mtimeNs === right.mtimeNs
    && left.ctimeNs === right.ctimeNs;
}

async function verifyFileDigest(path, identity, expectedSize, expectedDigest, signal) {
  const handle = await openObservedFile(path, identity);
  const buffer = Buffer.allocUnsafe(Math.min(expectedSize, 1024 * 1024));
  const digest = createHash("sha256");
  try {
    const before = await fileRevision(handle);
    if (before.size !== expectedSize) return false;
    let size = 0;
    while (size < expectedSize) {
      signal.throwIfAborted();
      const { bytesRead } = await handle.read(buffer, 0, Math.min(buffer.length, expectedSize - size), size);
      if (bytesRead === 0) return false;
      digest.update(buffer.subarray(0, bytesRead));
      size += bytesRead;
    }
    const after = await fileRevision(handle);
    return sameFileRevision(before, after) && digest.digest("hex") === expectedDigest;
  } finally {
    await handle.close();
  }
}

function changedFile(path) {
  return new Error(`project file changed while packing: ${path}`);
}

async function assertContained(path) {
  let target;
  try {
    target = await realpath(path);
  } catch (error) {
    if (error?.code === "ENOENT") throw changedFile(path);
    throw error;
  }
  const rel = relative(root, target);
  if (rel === ".." || rel.startsWith(`..${sep}`) || isAbsolute(rel)) throw changedFile(path);
  return target;
}

async function openObservedFile(path, identity) {
  const matches = (info) => info.isFile() && identity && sameFileRevision(statRevision(info), identity);
  const currentFile = async () => {
    try {
      return await lstat(path, { bigint: true });
    } catch (error) {
      if (error?.code === "ENOENT") throw changedFile(path);
      throw error;
    }
  };
  const before = await currentFile();
  if (!matches(before)) throw changedFile(path);
  const noFollow = process.platform === "win32" ? 0 : (constants.O_NOFOLLOW ?? 0);
  let handle;
  try {
    handle = await open(path, constants.O_RDONLY | noFollow);
  } catch (error) {
    if (error?.code === "ENOENT" || error?.code === "ELOOP") throw changedFile(path);
    throw error;
  }
  try {
    const opened = await handle.stat({ bigint: true });
    if (!matches(opened) || !noFollow && !matches(await currentFile())) throw changedFile(path);
    if (await assertContained(path) !== identity?.canonicalPath) throw changedFile(path);
    return handle;
  } catch (error) {
    await handle.close();
    throw error;
  }
}

function mapHeader(size) {
  if (size < 16) return Buffer.from([0x80 | size]);
  if (size < 0x10000) return Buffer.from([0xde, size >>> 8, size & 0xff]);
  const header = Buffer.alloc(5);
  header[0] = 0xdf;
  header.writeUInt32BE(size, 1);
  return header;
}

function arrayHeader(size) {
  if (size < 16) return Buffer.from([0x90 | size]);
  if (size < 0x10000) return Buffer.from([0xdc, size >>> 8, size & 0xff]);
  const header = Buffer.alloc(5);
  header[0] = 0xdd;
  header.writeUInt32BE(size, 1);
  return header;
}

function binaryHeader(size) {
  if (size < 0x100) return Buffer.from([0xc4, size]);
  if (size < 0x10000) return Buffer.from([0xc5, size >>> 8, size & 0xff]);
  const header = Buffer.alloc(5);
  header[0] = 0xc6;
  header.writeUInt32BE(size, 1);
  return header;
}
