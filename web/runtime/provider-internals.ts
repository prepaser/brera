import { assertFileWriteSize, fileReadLimit } from "./provider-policy.js";
import { digestBytes, digestRevision, equalBytes } from "./provider-digest.js";
import { abortableHostWait } from "./runtime-helpers.js";
import { Sha256, digestHex } from "./sha256.js";
import {
  markWriteUncertain,
  type FileProvider,
  type LocalIdentityLockManager,
  type OverlayStateRecord,
  type ProviderEntry,
  type ProviderFileRead,
  type ProviderProgressObserver,
  type ProviderRequestOptions,
  type ProviderReader,
  type ProviderScanFileReceipt,
  type ProviderScanReceipt,
  type ProviderSourceRevision,
  type ScanBatch,
  type ScanBatchOptions,
} from "./provider-types.js";
import {
  foldPath,
  hasOverlayAncestor,
  localParent,
  normalizedRevisionPaths,
  normalizePath,
  overlayPathKey,
  parentPath,
  pathParts,
} from "./provider-paths.js";
import {
  persistentProviderIdentity,
} from "./provider-locks.js";
import { openIdbDatabase, runIdbTransaction } from "./idb.js";
import { mapProviderTasks, sourceReceiptEntries } from "./provider-revision.js";
import { isProjectFile } from "./provider-project.js";
import { MAX_PROJECT_DIRECTORIES, SCAN_READ_CONCURRENCY, isProjectExtensionPath, runtimeConfigPaths, scanIncludesFile, scanPolicyFromFiles } from "./project-scan-policy.js";
import {
  MAX_RESOURCE_DIRECTORIES,
  MAX_RESOURCE_FILES,
} from "./resource-limits.js";
import {
  MAX_OVERLAY_STATES_PER_SCOPE,
  OVERLAY_RESERVATION_MS,
  OVERLAY_STATE_DATABASE,
  OVERLAY_STATE_STORE,
  overlayMutationTails,
  overlayReadGroups,
  volatileOverlayStates,
} from "./provider-overlay-state.js";

export const MAX_RESOURCE_BYTES = 1024 * 1024 * 1024;
const EMPTY_RESOURCE_DIGEST = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
const resourceSizes = new WeakMap<FileProvider, Map<string, { digest: string; bytes: number }>>();
export const overlayStateReader = Symbol("overlayStateReader");
export const overlayListingCache = Symbol("overlayListingCache");

export class OverlayListingCache extends Map<FileProvider, Map<string, Promise<ProviderEntry[]>>> {
  readonly indices = new WeakMap<ProviderEntry[], Map<string, ProviderEntry[]>>();
}

export class OverlayStateReader {
  #database: Promise<IDBDatabase> | null = null;
  #closed = false;

  async read<T>(operation: (database: IDBDatabase) => Promise<T>): Promise<T> {
    for (let attempt = 0; ; attempt++) {
      if (this.#closed) throw new DOMException("The operation was aborted", "AbortError");
      const pending = this.#database ??= openOverlayStateDatabase().then((database) => {
        const invalidate = (): void => {
          if (this.#database === pending) this.#database = null;
        };
        const versionchange = database.onversionchange;
        database.onversionchange = (event) => {
          invalidate();
          versionchange?.call(database, event);
        };
        database.onclose = invalidate;
        return database;
      });
      let database: IDBDatabase;
      try {
        database = await pending;
      } catch (error) {
        if (this.#database === pending) this.#database = null;
        throw error;
      }
      if (this.#closed) {
        database.close();
        throw new DOMException("The operation was aborted", "AbortError");
      }
      try {
        return await operation(database);
      } catch (error) {
        if (!(error instanceof DOMException) || error.name !== "InvalidStateError" || attempt > 0) throw error;
        if (this.#database === pending) this.#database = null;
        database.close();
      }
    }
  }

  close(): void {
    this.#closed = true;
    const pending = this.#database;
    this.#database = null;
    if (pending) void pending.then((database) => database.close(), () => undefined);
  }
}

export function knownResourceSize(provider: FileProvider, path: string, digest: string): number | undefined {
  const entry = resourceSizes.get(provider)?.get(path);
  return entry?.digest === digest ? entry.bytes : undefined;
}

export class OverlayStateBusyError extends Error {
  constructor(path: string) {
    super(`overlay state transition for ${path} is in progress; retry later`);
    this.name = "OverlayStateBusyError";
  }
}

export interface LocalFileSnapshot {
  readonly directory: FileSystemDirectoryHandle;
  readonly name: string;
  readonly file: FileSystemFileHandle;
  readonly data: Uint8Array;
}

export async function localFileSnapshot(
  root: FileSystemDirectoryHandle,
  path: string,
): Promise<LocalFileSnapshot | null> {
  try {
    const { directory, name } = await localParent(root, pathParts(path), false);
    const file = await directory.getFileHandle(name);
    const data = await readBoundedFile(await file.getFile(), path, fileReadLimit(path));
    return {
      directory,
      name,
      file,
      data,
    };
  } catch (error) {
    if (error instanceof DOMException && error.name === "NotFoundError") return null;
    throw error;
  }
}

export async function sameLocalEntry(
  first: FileSystemHandle,
  second: FileSystemHandle,
): Promise<boolean> {
  if (first === second) return true;
  return typeof first.isSameEntry === "function" ? first.isSameEntry(second) : false;
}

export async function writeLocalFileHandleIfUnchanged(
  file: FileSystemFileHandle,
  data: Uint8Array,
  expected: Uint8Array,
  path: string,
  signal: AbortSignal | undefined,
  assertOwned: () => Promise<void>,
): Promise<boolean> {
  const writable = await file.createWritable();
  let closeDispatched = false;
  try {
    await assertOwned();
    const current = await readBoundedFile(await file.getFile(), path, fileReadLimit(path));
    if (!equalBytes(current, expected)) {
      await writable.abort?.();
      return false;
    }
    await writable.write(data.slice().buffer as ArrayBuffer);
    signal?.throwIfAborted();
    await assertOwned();
    let stagedCurrent: Uint8Array;
    try {
      stagedCurrent = await readBoundedFile(await file.getFile(), path, fileReadLimit(path));
    } catch (error) {
      if (error instanceof DOMException && error.name === "NotFoundError") {
        await writable.abort?.();
        return false;
      }
      throw error;
    }
    if (!equalBytes(stagedCurrent, expected)) {
      await writable.abort?.();
      return false;
    }
    await assertOwned();
    closeDispatched = true;
    await writable.close();
    return true;
  } catch (error) {
    if (closeDispatched) markWriteUncertain(error);
    await writable.abort?.().catch(() => undefined);
    throw error;
  }
}

export async function writeLocalFileHandle(
  file: FileSystemFileHandle,
  data: Uint8Array,
  signal: AbortSignal | undefined,
  assertOwned: () => Promise<void>,
): Promise<void> {
  const writable = await file.createWritable();
  let closeDispatched = false;
  try {
    await assertOwned();
    await writable.write(data.slice().buffer as ArrayBuffer);
    signal?.throwIfAborted();
    await assertOwned();
    closeDispatched = true;
    await writable.close();
  } catch (error) {
    if (closeDispatched) markWriteUncertain(error);
    await writable.abort?.().catch(() => undefined);
    throw error;
  }
}
export async function captureProviderSourceRevision(
  provider: FileProvider,
  paths: readonly string[],
  options: ProviderRequestOptions = {},
): Promise<ProviderSourceRevision> {
  options.signal?.throwIfAborted();
  if (provider.captureSourceRevision) {
    return abortableHostWait(provider.captureSourceRevision(paths, options), options.signal);
  }
  return captureProviderFileRevision(provider, paths, options);
}

export async function captureProjectRevision(
  provider: FileProvider,
  paths: readonly string[],
  options: ProviderRequestOptions & Pick<ScanBatchOptions, "localSources"> = {},
  onPhase?: (phase: "sources" | "folders") => void,
): Promise<{ source: ProviderSourceRevision; inventory: string }> {
  options.signal?.throwIfAborted();
  if ((provider.kind !== "local" && provider.kind !== "zip") || !provider.createScanBatch || provider.captureFileRevision) {
    onPhase?.("sources");
    const source = await captureProviderSourceRevision(provider, paths, options);
    onPhase?.("folders");
    const inventory = await providerInventoryRevision(provider, paths, options, source.receipt);
    return { source, inventory };
  }
  const reader = provider.createScanBatch({
    verifyOnly: true,
    ...(options.onProgress && { onEntry: () => options.onProgress?.(0) }),
    ...(options.localSources && { localSources: options.localSources }),
  });
  const files = new Map<string, Uint8Array>();
  onPhase?.("folders");
  const inventory = await providerInventoryRevision(provider, paths, options, undefined, { reader, files });
  onPhase?.("sources");
  const source = await captureReaderRevision(reader, paths, options, files, options.localSources ? SCAN_READ_CONCURRENCY : undefined);
  return { source, inventory };
}

async function captureReaderRevision(
  reader: ProviderReader,
  paths: readonly string[],
  options: ProviderRequestOptions,
  cached?: ReadonlyMap<string, Uint8Array>,
  concurrency = 8,
): Promise<ProviderSourceRevision> {
  const files = await mapProviderTasks(
    normalizedRevisionPaths(paths),
    concurrency,
    options.signal,
    async (path, signal): Promise<ProviderScanFileReceipt> => {
      const data = cached?.get(path);
      const read = data === undefined
        ? await readProviderFileWithReceipt(reader, path, options, signal)
        : { digest: await digestBytes(data) };
      options.onProgress?.(0);
      return { path, digest: read.digest };
    },
  );
  const receipt: ProviderScanReceipt = { kind: "files", files };
  return { receipt, revision: await providerSourceRevision(receipt) };
}

export async function captureProviderFileRevision(
  provider: FileProvider,
  paths: readonly string[],
  options: ProviderRequestOptions = {},
): Promise<ProviderSourceRevision> {
  options.signal?.throwIfAborted();
  const reader = provider.createReadBatch?.() ?? provider;
  if (!provider.captureFileRevision) return captureReaderRevision(reader, paths, options);
  const files = await abortableHostWait(provider.captureFileRevision(paths, options), options.signal);
  const receipt: ProviderScanReceipt = { kind: "files", files };
  return { receipt, revision: await providerSourceRevision(receipt) };
}

export async function providerSourceRevision(receipt: ProviderScanReceipt): Promise<string> {
  return digestRevision(sourceReceiptEntries(receipt));
}

export function providerSourceReceiptMatches(
  expected: ProviderScanReceipt,
  actual: ProviderScanReceipt,
): boolean {
  if (expected.kind !== actual.kind) return false;
  if (expected.kind === "artifact" && actual.kind === "artifact") {
    if (
      expected.path !== actual.path ||
      expected.origin !== actual.origin ||
      expected.scope !== actual.scope ||
      expected.contentDigest !== actual.contentDigest ||
      ((!expected.scope || !expected.contentDigest) && expected.digest !== actual.digest)
    ) return false;
    return providerSourceFilesMatch(expected.files, actual.files);
  }
  if (expected.kind !== "files" || actual.kind !== "files") return false;
  return providerSourceFilesMatch(expected.files, actual.files);
}

function providerSourceFilesMatch(
  expected: readonly ProviderScanFileReceipt[] | undefined,
  actual: readonly ProviderScanFileReceipt[] | undefined,
): boolean {
  if ((expected?.length ?? 0) !== (actual?.length ?? 0)) return false;
  const compare = (left: ProviderScanFileReceipt, right: ProviderScanFileReceipt): number =>
    left.path < right.path ? -1 : left.path > right.path ? 1 :
      left.digest < right.digest ? -1 : left.digest > right.digest ? 1 : 0;
  const leftFiles = [...(expected ?? [])].sort(compare);
  const rightFiles = [...(actual ?? [])].sort(compare);
  for (let index = 0; index < leftFiles.length; index += 1) {
    const left = leftFiles[index]!;
    const right = rightFiles[index]!;
    if (left.path !== right.path || left.digest !== right.digest) return false;
  }
  return true;
}

export async function verifyProviderScanReceipt(
  provider: FileProvider,
  receipt: ProviderScanReceipt,
  options: ProviderRequestOptions = {},
): Promise<boolean> {
  options.signal?.throwIfAborted();
  if (provider.verifyScanReceipt) return provider.verifyScanReceipt(receipt, options);
  if (receipt.kind !== "files") return false;
  const reader = provider.createReadBatch?.() ?? provider;
  const values = await mapProviderTasks(
    receipt.files,
    8,
    options.signal,
    async ({ path, digest }, signal) => {
      const read = await readProviderFileWithReceipt(reader, path, {
        ...options,
        expectedDigest: digest,
      }, signal);
      options.onProgress?.(0);
      return read.digest;
    },
  );
  return values.every((value, index) => value === receipt.files[index]?.digest);
}

export async function readProviderFileWithReceipt(
  provider: ProviderReader,
  path: string,
  options: ProviderRequestOptions,
  signal?: AbortSignal,
): Promise<ProviderFileRead> {
  if (provider.readFileWithReceipt) {
    return abortableHostWait(provider.readFileWithReceipt(path, {
      ...options,
      ...(signal ? { signal } : {}),
    }), signal);
  }
  let reported = false;
  const data = await abortableHostWait(
    provider.readFile(path, signal, (bytes) => {
      if (bytes > 0) reported = true;
      options.onProgress?.(bytes);
    }),
    signal,
  );
  if (!reported) options.onProgress?.(data?.byteLength ?? 0);
  return { data, digest: data ? await digestBytes(data) : "missing" };
}

type ProviderDirectoryEntriesHandler = (
  directory: string,
  entries: readonly ProviderEntry[],
) => readonly string[];

function directoryBatch(provider: FileProvider, options: ProviderRequestOptions): ScanBatch {
  return provider.createScanBatch?.({
    includeFiles: false,
    ...(options.onProgress && { onEntry: () => options.onProgress?.(0) }),
  }) ?? provider;
}

async function walkProviderDirectories(
  provider: Pick<FileProvider, "list">,
  initial: readonly string[],
  limit: number,
  limitMessage: string,
  options: ProviderRequestOptions,
  onEntries: ProviderDirectoryEntriesHandler,
  limitPath = false,
  countDirectory: (path: string) => boolean = () => true,
): Promise<void> {
  const pending = [...new Set(initial)].sort();
  let directoryCount = pending.filter(countDirectory).length;
  if (directoryCount > limit) throw new Error(`${limitMessage}${limitPath ? ` at ${pending[limit]}` : ""}`);
  const seen = new Set(pending);
  let cursor = 0;
  let running = 0;
  let failed = false;
  const controller = new AbortController();
  const abort = () => controller.abort(options.signal?.reason);
  options.signal?.addEventListener("abort", abort, { once: true });
  if (options.signal?.aborted) abort();
  const progress = (bytes: number) => {
    if (!controller.signal.aborted) options.onProgress?.(bytes);
  };
  const waiters: (() => void)[] = [];
  const wake = (): void => {
    while (waiters.length > 0) waiters.shift()!();
  };
  const worker = async (): Promise<void> => {
    while (true) {
      if (failed) return;
      controller.signal.throwIfAborted();
      let directory: string | undefined;
      if (cursor < pending.length) {
        directory = pending[cursor++];
        running += 1;
      } else if (running === 0) {
        return;
      } else {
        await new Promise<void>((resolve) => waiters.push(resolve));
        continue;
      }
      try {
        const listed = await abortableHostWait(
          provider.list(directory!, controller.signal, progress),
          controller.signal,
        );
        const children = onEntries(directory!, listed);
        for (const child of children) {
          if (seen.has(child)) continue;
          if (countDirectory(child) && ++directoryCount > limit) throw new Error(`${limitMessage}${limitPath ? ` at ${child}` : ""}`);
          seen.add(child);
          pending.push(child);
        }
        progress(0);
      } catch (error) {
        failed = true;
        controller.abort(error);
        wake();
        throw error;
      } finally {
        running -= 1;
        wake();
      }
    }
  };
  try {
    await Promise.all(Array.from({ length: 8 }, worker));
  } finally {
    options.signal?.removeEventListener("abort", abort);
    controller.abort();
    wake();
  }
}

const inventoryConfigCache = new WeakMap<FileProvider, Map<string, { digest: string; data: Uint8Array }>>();

export async function providerInventoryRevision(
  provider: FileProvider,
  paths: readonly string[],
  options: ProviderRequestOptions = {},
  sourceReceipt?: ProviderScanReceipt,
  observations?: { reader: ScanBatch; listings?: Map<string, ProviderEntry[]>; files: Map<string, Uint8Array> },
): Promise<string> {
  options.signal?.throwIfAborted();
  if (sourceReceipt?.kind === "artifact") {
    return digestRevision([sourceReceipt.origin ?? "", sourceReceipt.scope ?? "", sourceReceipt.path, sourceReceipt.contentDigest ?? sourceReceipt.digest]);
  }
  const reader = observations?.reader ?? directoryBatch(provider, options);
  const knownFiles = new Set<string>();
  for (const path of normalizedRevisionPaths(paths)) {
    knownFiles.add(foldPath(path));
  }
  const entries = new Set<string>();
  const listings = observations?.listings ?? new Map<string, ProviderEntry[]>();
  const root = await abortableHostWait(reader.list("", options.signal, options.onProgress), options.signal);
  options.signal?.throwIfAborted();
  listings.set("", root);
  const configEntries = [...root];
  for (const entry of root) {
    if (!entry.directory || entry.literalBackslash || entry.invalidUtf8 || !/^(csv|debug)$/i.test(entry.path)) continue;
    const listed = await abortableHostWait(reader.list(entry.path, options.signal, options.onProgress), options.signal);
    options.signal?.throwIfAborted();
    listings.set(entry.path, listed);
    configEntries.push(...listed);
  }
  const configPaths = runtimeConfigPaths(configEntries.filter((entry) => !entry.directory && !entry.invalidUtf8 && !entry.literalBackslash).map((entry) => entry.path));
  const configFiles: { path: string; data: Uint8Array }[] = [];
  const previousConfig = inventoryConfigCache.get(provider);
  const validated = sourceReceipt?.kind === "files" ? new Map(sourceReceipt.files.map(({ path, digest }) => [path, digest])) : new Map<string, string>();
  const nextConfig = new Map<string, { digest: string; data: Uint8Array }>();
  if (reader.readFile) for (const path of configPaths) {
    const cached = previousConfig?.get(path);
    const data = cached && validated.get(path) === cached.digest
      ? cached.data
      : await abortableHostWait(reader.readFile(path, options.signal, options.onProgress), options.signal);
    options.signal?.throwIfAborted();
    if (data) {
      configFiles.push({ path, data });
      nextConfig.set(path, { digest: cached?.data === data ? cached.digest : await digestBytes(data), data });
      observations?.files.set(path, data);
    }
  }
  inventoryConfigCache.set(provider, nextConfig);
  const policy = scanPolicyFromFiles(configFiles);
  const inventoryProvider = {
    list: async (path: string, signal?: AbortSignal, onProgress?: ProviderProgressObserver) => {
      signal?.throwIfAborted();
      const result = listings.get(path) ?? await reader.list(path, signal, onProgress);
      signal?.throwIfAborted();
      observations?.listings?.set(path, result);
      return result;
    },
  };
  let standardRoots = false;
  await walkProviderDirectories(
    inventoryProvider,
    [""],
    MAX_INVENTORY_DIRECTORIES,
    "provider inventory exceeds directory limit",
    options,
    (directory, listed) => {
      if (directory === "") {
        standardRoots = listed.some((entry) => entry.directory && !entry.literalBackslash && !entry.invalidUtf8 && /^(erb|csv)$/i.test(entry.path));
      }
      for (const entry of listed) {
        if (entry.literalBackslash || entry.invalidUtf8) {
          const physical = entry.path.replaceAll("\\", "_");
          if (parentPath(entry.path) !== directory || hasSkippedInventorySegment(physical)) continue;
          if (entry.directory) {
            if (standardRoots ? !/^(erb|csv)\//i.test(entry.path) : !policy.searchSubdirectory) continue;
          } else if (!isInventoryFile(physical, knownFiles) || !scanIncludesFile(physical, policy, standardRoots)) continue;
          entries.add(`${entry.path}\0${entry.invalidUtf8 ? "u" : "b"}${entry.directory ? "d" : "f"}`);
          if (entries.size > MAX_INVENTORY_ENTRIES) throw new Error("provider inventory exceeds entry limit");
          continue;
        }
        const path = normalizePath(entry.path);
        if (parentPath(path) !== directory || entry.directory) continue;
        if (!isInventoryFile(path, knownFiles) || !scanIncludesFile(path, policy, standardRoots)) continue;
        entries.add(`${path}\0f`);
        if (entries.size > MAX_INVENTORY_ENTRIES) throw new Error("provider inventory exceeds entry limit");
      }
      return listed.filter((entry) => entry.directory && !entry.literalBackslash && !entry.invalidUtf8).map((entry) => entry.path)
        .filter((path) => {
          if (hasSkippedInventorySegment(path)) return false;
          const parts = normalizePath(path).split("/");
          const root = parts[0]?.toLowerCase();
          if (!standardRoots) return policy.searchSubdirectory || (root === "debug" && parts.length === 1);
          return root === "erb" || root === "csv" || (root === "debug" && parts.length === 1);
        });
    },
    false,
    (path) => path !== "" && !(path.toLowerCase() === "debug" && (standardRoots || !policy.searchSubdirectory)),
  );
  return digestRevision([...entries].sort());
}

export async function providerResourceRevision(
  provider: FileProvider,
  options: ProviderRequestOptions = {},
  overlay?: ResourceMemoryOverlay | null,
): Promise<string> {
  return (await providerResourceInventory(provider, options, overlay)).revision;
}

export interface ResourceInventory {
  readonly revision: string;
  readonly files: readonly ResourceInventoryFile[];
}

interface ResourceInventoryFile {
  readonly path: string;
  readonly digest: string;
  readonly bytes: number;
}

export function providerResourceInventory(
  provider: FileProvider,
  options: ProviderRequestOptions = {},
  overlay?: ResourceMemoryOverlay | null,
): Promise<ResourceInventory> {
  return resourceRevision(provider, options, overlay ? captureResourceOverlay(overlay, options.signal) : undefined);
}

export async function verifyProviderResourceInventory(
  provider: FileProvider,
  baseline: ResourceInventory,
  overlay: ResourceMemoryOverlay,
  options: ProviderRequestOptions = {},
): Promise<{ readonly inventory: ResourceInventory; readonly matches: boolean }> {
  const snapshot = captureResourceOverlay(overlay, options.signal);
  const digests = new Map<string, string>();
  const expected = await overlayResourceInventory(baseline, snapshot, digests, options.signal);
  const inventory = await resourceRevision(provider, options, snapshot, digests);
  return { inventory, matches: inventory.revision === expected.revision };
}

export function projectResourceOverlayInventory(
  baseline: ResourceInventory,
  overlay: ResourceMemoryOverlay,
  signal?: AbortSignal,
): Promise<ResourceInventory> {
  return overlayResourceInventory(baseline, captureResourceOverlay(overlay, signal), new Map(), signal);
}

async function resourceRevision(
  provider: FileProvider,
  options: ProviderRequestOptions,
  snapshot?: CapturedResourceOverlay,
  overlayDigests?: ReadonlyMap<string, string>,
): Promise<ResourceInventory> {
  const archived = new Map<string, NonNullable<ProviderEntry["archive"]>>();
  const batch = provider.kind === "local" ? provider.createScanBatch?.({ includeResources: true, ...(options.onProgress && { onEntry: () => options.onProgress?.(0) }) }) : undefined;
  const paths = await resourcePaths(provider, options, snapshot, archived, batch);
  let bytes = 0;
  const progress = (delta: number, path?: string, notify = true): void => {
    if (delta > 0) {
      bytes += delta;
      if (bytes > MAX_RESOURCE_BYTES) {
        throw new Error(`resource revision exceeds byte limit${path ? ` at ${path}` : ""}`);
      }
    }
    if (notify) options.onProgress?.(delta);
  };
  let sizes = resourceSizes.get(provider);
  if (!sizes) {
    sizes = new Map();
    resourceSizes.set(provider, sizes);
  }
  const sizeCache = sizes;
  let active = true;
  const stateReader = new OverlayStateReader();
  const listings = new OverlayListingCache();
  const reader = batch ?? provider.createReadBatch?.() ?? provider;
  const files = await mapProviderTasks(paths, 8, options.signal, async (path, signal) => {
    const memory = snapshot?.files.get(foldPath(path));
    if (memory && memory.path === path) {
      progress(memory.data.byteLength, path);
      signal?.throwIfAborted();
      const digest = overlayDigests?.get(path) ?? await abortableHostWait(digestBytes(memory.data), signal);
      signal?.throwIfAborted();
      options.onProgress?.(0);
      return { path, digest, bytes: memory.data.byteLength };
    }
    const entry = archived.get(path);
    if (entry) {
      progress(entry.bytes, path);
      return { path, ...entry };
    }
    let observed = 0;
    const request = {
      ...options,
      [overlayStateReader]: stateReader,
      [overlayListingCache]: listings,
      ...(signal ? { signal } : {}),
      ...(sizeCache.get(path)?.digest ? { expectedDigest: sizeCache.get(path)!.digest } : {}),
      onProgress: (delta: number) => {
        if (!active || signal?.aborted) return;
        if (delta > 0) observed += delta;
        progress(delta, path);
      },
    };
    let size: number | undefined;
    let receipts: readonly ProviderScanFileReceipt[];
    if (provider.kind === "local" && reader.openFile && options.localResources) {
      const started = performance.now();
      const file = await abortableHostWait(reader.openFile(path, signal), signal);
      const opened = performance.now();
      signal?.throwIfAborted();
      let entries = options.localResources.files.get(provider);
      if (!entries) options.localResources.files.set(provider, entries = new Map());
      if (file && file.size > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
      const cached = entries.get(path);
      if (file instanceof File && file.lastModified > 0 && cached?.size === file.size && cached.modified === file.lastModified) {
        receipts = [{ path, digest: cached.digest, bytes: file.size }];
        options.localResources.record?.(opened - started, 0, true, 0);
      } else {
        const data = file ? new Uint8Array(await abortableHostWait(file.arrayBuffer(), signal)) : null;
        const finished = performance.now();
        signal?.throwIfAborted();
        const digest = data ? await digestBytes(data) : "missing";
        if (file instanceof File && file.lastModified > 0) entries.set(path, { size: file.size, modified: file.lastModified, digest });
        else entries.delete(path);
        receipts = [{ path, digest, bytes: data?.byteLength ?? 0 }];
        options.localResources.record?.(opened - started, finished - opened, false, data?.byteLength ?? 0);
      }
    } else if (provider.captureFileRevision) {
      receipts = await abortableHostWait(provider.captureFileRevision([path], request), signal);
    } else {
      const read = await readProviderFileWithReceipt(reader, path, request, signal);
      size = read.data?.byteLength;
      receipts = [{ path, digest: read.digest }];
    }
    if (!provider.captureFileRevision) options.onProgress?.(0);
    if (receipts.length !== 1 || receipts[0]?.path !== path) {
      throw new Error(`resource revision returned an invalid receipt for ${path}`);
    }
    const receipt = receipts[0];
    if (receipt.bytes !== undefined) {
      if (!Number.isSafeInteger(receipt.bytes) || receipt.bytes < 0) {
        throw new Error(`resource revision returned an invalid size for ${path}`);
      }
      size = receipt.bytes;
    }
    if (size !== undefined && size > observed) {
      progress(size - observed, path);
      observed = size;
    }
    if (size === undefined && receipt.digest !== "missing" && receipt.digest !== EMPTY_RESOURCE_DIGEST) {
      const cached = sizeCache.get(path);
      if (cached?.digest === receipt.digest) {
        size = cached.bytes;
        if (size > observed) progress(size - observed, path, false);
      } else {
        const { expectedDigest: _expectedDigest, ...fresh } = request;
        const read = await readProviderFileWithReceipt(reader, path, {
          ...fresh,
          onProgress: (delta) => {
            if (active && !signal?.aborted) options.onProgress?.(delta);
          },
        }, signal);
        if (read.digest !== receipt.digest || read.data === null) {
          throw new Error(`resource changed while measuring ${path}`);
        }
        size = read.data.byteLength;
        if (size > observed) progress(size - observed, path, false);
      }
    }
    if (receipt.digest === "missing") sizeCache.delete(path);
    else {
      if (!sizeCache.has(path) && sizeCache.size >= MAX_RESOURCE_ENTRIES) {
        const oldest = sizeCache.keys().next().value;
        if (oldest !== undefined) sizeCache.delete(oldest);
      }
      sizeCache.set(path, { digest: receipt.digest, bytes: size ?? observed });
    }
    return { path, digest: receipt.digest, bytes: size ?? observed };
  }).finally(() => {
    active = false;
    stateReader.close();
  });
  return makeResourceInventory(files);
}

function makeResourceInventory(files: readonly ResourceInventoryFile[]): ResourceInventory {
  const hash = new Sha256();
  const append = (value: string): void => {
    const data = new Uint8Array(4 + value.length * 2);
    const view = new DataView(data.buffer);
    view.setUint32(0, value.length);
    for (let index = 0; index < value.length; index += 1) view.setUint16(4 + index * 2, value.charCodeAt(index));
    hash.update(data);
  };
  append("brera-resource-revision");
  for (const file of files) {
    append(file.path);
    append(file.digest);
  }
  return Object.freeze({
    revision: digestHex(hash.digest()),
    files: Object.freeze(files.map((file) => Object.freeze({ ...file }))),
  });
}

export async function providerResourcePaths(
  provider: FileProvider,
  options: ProviderRequestOptions = {},
): Promise<string[]> {
  return resourcePaths(provider, options);
}

async function resourcePaths(
  provider: FileProvider,
  options: ProviderRequestOptions,
  overlay?: CapturedResourceOverlay,
  archived?: Map<string, NonNullable<ProviderEntry["archive"]>>,
  batch?: ScanBatch,
): Promise<string[]> {
  const reader = batch ?? directoryBatch(provider, options);
  const directories = new Set<string>();
  options.signal?.throwIfAborted();
  for (const entry of await abortableHostWait(reader.list("", options.signal, options.onProgress), options.signal)) {
    if (!entry.directory || entry.literalBackslash || entry.invalidUtf8) continue;
    const path = normalizePath(entry.path);
    if (parentPath(path) === "" && RESOURCE_ROOTS.has(path.toLowerCase()) && !resourceOverlayShadows(overlay, path)) directories.add(path);
  }
  const paths = new Set<string>();
  await walkProviderDirectories(
    reader,
    [...directories],
    MAX_RESOURCE_DIRECTORIES,
    "resource inventory exceeds directory limit",
    options,
    (directory, listed) => {
      for (const entry of listed) {
        if (entry.invalidUtf8 || entry.literalBackslash) continue;
        const path = normalizePath(entry.path);
        if (parentPath(path) !== directory || entry.directory || resourceOverlayShadows(overlay, path)) continue;
        if (!isResourceFile(path)) continue;
        if (entry.archive) archived?.set(path, entry.archive);
        paths.add(path);
        if (paths.size > MAX_RESOURCE_ENTRIES) {
          throw new Error(`resource inventory exceeds file limit at ${path}`);
        }
      }
      return listed.filter((entry) => entry.directory && !entry.literalBackslash && !entry.invalidUtf8).map((entry) => normalizePath(entry.path))
        .filter((path) => !hasSkippedResourceSegment(path) && parentPath(path) === directory && !resourceOverlayShadows(overlay, path));
    },
    true,
  );
  for (const file of overlay?.files.values() ?? []) {
    paths.add(file.path);
    if (paths.size > MAX_RESOURCE_ENTRIES) throw new Error(`resource inventory exceeds file limit at ${file.path}`);
  }
  return [...paths].sort();
}

type ResourceOverlayFile = { readonly path: string; readonly data: Uint8Array };

export interface ResourceMemoryOverlay {
  readonly files: ReadonlyMap<string, ResourceOverlayFile>;
  readonly deleted: ReadonlySet<string>;
}

export interface ResourceOverlayMask {
  readonly shadows: ReadonlySet<string> | ReadonlyMap<string, unknown>;
  readonly deleted: ReadonlySet<string>;
}

interface CapturedResourceOverlay extends ResourceOverlayMask {
  readonly files: ReadonlyMap<string, ResourceOverlayFile>;
}

function spriteResource(path: string): boolean {
  return path.split("/", 1)[0]?.toLowerCase() === "resources";
}

export function replayResourceInventoriesMatch(
  before: ResourceInventory,
  after: ResourceInventory,
  current: ResourceOverlayMask,
  recorded: ResourceOverlayMask,
): boolean {
  if (before.revision === after.revision) return true;
  const visible = ({ path }: ResourceInventoryFile): boolean =>
    !spriteResource(path) || !resourceOverlayShadows(current, path) || !resourceOverlayShadows(recorded, path);
  return providerSourceFilesMatch(before.files.filter(visible), after.files.filter(visible));
}

async function overlayResourceInventory(
  baseline: ResourceInventory,
  overlay: CapturedResourceOverlay,
  digests: Map<string, string>,
  signal?: AbortSignal,
): Promise<ResourceInventory> {
  const files = baseline.files.filter((file) => !spriteResource(file.path) || !resourceOverlayShadows(overlay, file.path));
  let bytes = files.reduce((sum, file) => sum + file.bytes, 0);
  for (const file of overlay.files.values()) {
    if (!spriteResource(file.path)) continue;
    signal?.throwIfAborted();
    const digest = await abortableHostWait(digestBytes(file.data), signal);
    digests.set(file.path, digest);
    files.push({ path: file.path, digest, bytes: file.data.byteLength });
    bytes += file.data.byteLength;
    if (files.length > MAX_RESOURCE_ENTRIES) throw new Error(`resource inventory exceeds file limit at ${file.path}`);
    if (bytes > MAX_RESOURCE_BYTES) throw new Error(`resource revision exceeds byte limit at ${file.path}`);
  }
  files.sort((left, right) => left.path < right.path ? -1 : left.path > right.path ? 1 : 0);
  return makeResourceInventory(files);
}

function captureResourceOverlay(overlay: ResourceMemoryOverlay, signal?: AbortSignal): CapturedResourceOverlay {
  const source = new Map<string, ResourceOverlayFile>();
  for (const [key, file] of overlay.files) {
    signal?.throwIfAborted();
    const path = normalizePath(file.path);
    if (!resourceOverlayRelevant(path)) continue;
    if (key !== foldPath(path)) throw new Error(`invalid memory resource key for ${path}`);
    source.set(key, { path, data: file.data });
  }
  const deleted = new Set<string>();
  for (const path of overlay.deleted) {
    signal?.throwIfAborted();
    if (resourceOverlayRelevant(path)) deleted.add(path);
  }
  const files = new Map<string, ResourceOverlayFile>();
  let bytes = 0;
  for (const [key, file] of source) {
    signal?.throwIfAborted();
    if (!isResourceFile(file.path) || deleted.has(key) || hasOverlayAncestor(key, source, deleted)) continue;
    if (files.size >= MAX_RESOURCE_ENTRIES) throw new Error(`resource inventory exceeds file limit at ${file.path}`);
    assertFileWriteSize(file.path, file.data);
    bytes += file.data.byteLength;
    if (bytes > MAX_RESOURCE_BYTES) throw new Error(`resource revision exceeds byte limit at ${file.path}`);
    files.set(key, { path: file.path, data: file.data.slice() });
  }
  return { files, shadows: new Set(source.keys()), deleted };
}

function resourceOverlayRelevant(path: string): boolean {
  const normalized = normalizePath(path, true);
  return normalized !== "" && (RESOURCE_ROOTS.has(normalized.toLowerCase()) || isResourceFile(normalized));
}

function resourceOverlayShadows(overlay: ResourceOverlayMask | undefined, path: string): boolean {
  if (!overlay) return false;
  const key = foldPath(normalizePath(path, true));
  return overlay.shadows.has(key) || overlay.deleted.has(key) || hasOverlayAncestor(key, overlay.shadows, overlay.deleted);
}

export function isResourceFile(path: string): boolean {
  const normalized = normalizePath(path);
  const [root, ...parts] = normalized.toLowerCase().split("/");
  return parts.length > 0 && RESOURCE_ROOTS.has(root ?? "") && !hasSkippedResourceSegment(parentPath(normalized));
}

export function hasSkippedResourceSegment(path: string): boolean {
  return path.split("/").some((part) =>
    [".git", ".svn", "node_modules", "sav", "save", "private", "cache", "temp", ".brera-generator"].includes(
      part.toLowerCase(),
    )
  );
}

export function isInventoryFile(path: string, knownFiles: ReadonlySet<string>): boolean {
  if (hasSkippedInventorySegment(path)) return false;
  if (knownFiles.has(foldPath(path))) return true;
  return isProjectFile(path);
}

export function hasSkippedInventorySegment(path: string): boolean {
  return isProjectExtensionPath(path) || path.split("/").some((part) =>
    [".git", ".svn", "node_modules", "sav", ".brera-generator"].includes(part.toLowerCase()),
  );
}

export async function readBoundedFile(
  file: File,
  name: string,
  limit: number,
): Promise<Uint8Array> {
  if (file.size > limit) throw new Error(`${name} exceeds byte limit`);
  const data = new Uint8Array(await file.arrayBuffer());
  if (data.byteLength > limit) throw new Error(`${name} exceeds byte limit`);
  return data;
}

export async function overlayStateScope(base: string, id: string, overlay: string): Promise<string> {
  if (!indexedDbAvailable()) return `${base}\0${id}\0${overlay}`;
  const [persistentBase, persistentOverlay] = await Promise.all([
    persistentProviderIdentity(base),
    persistentProviderIdentity(overlay),
  ]);
  return `${persistentBase}\0${id}\0${persistentOverlay}`;
}

export function overlayStateKey(scope: string, path: string): string {
  return `${scope}\0${overlayPathKey(path)}`;
}

export function withOverlayMutationLock<T>(
  scope: string,
  operation: () => Promise<T>,
  signal?: AbortSignal,
  mode: "exclusive" | "shared" = "exclusive",
): Promise<T> {
  const name = `brera-overlay-state:${scope}`;
  const locks = (globalThis.navigator as Navigator & { locks?: LocalIdentityLockManager }).locks;
  if (locks) {
    return locks.request<T>(
      name,
      { mode, ...(signal ? { signal } : {}) },
      operation,
    );
  }
  if (mode === "shared") {
    let group = overlayReadGroups.get(name);
    if (!group) {
      const base = overlayMutationTails.get(name) ?? Promise.resolve();
      let release!: () => void;
      const complete = new Promise<void>((resolve) => { release = resolve; });
      const settled = base.then(() => complete);
      group = { base, settled, release, pending: 0 };
      overlayReadGroups.set(name, group);
      overlayMutationTails.set(name, settled);
    }
    const owned = group;
    owned.pending += 1;
    return abortableHostWait(owned.base, signal).then(() => {
      signal?.throwIfAborted();
      return operation();
    }).finally(() => {
      owned.pending -= 1;
      if (owned.pending !== 0) return;
      if (overlayReadGroups.get(name) === owned) overlayReadGroups.delete(name);
      owned.release();
      void owned.settled.then(() => {
        if (overlayMutationTails.get(name) === owned.settled) overlayMutationTails.delete(name);
      });
    });
  }
  overlayReadGroups.delete(name);
  const tail = overlayMutationTails.get(name) ?? Promise.resolve();
  const result = abortableHostWait(tail, signal).then(() => {
    signal?.throwIfAborted();
    return operation();
  });
  const completion = result.then(() => undefined, () => undefined);
  const settled = tail.then(() => completion);
  overlayMutationTails.set(name, settled);
  void settled.then(() => {
    if (overlayMutationTails.get(name) === settled) overlayMutationTails.delete(name);
  });
  return result;
}

export async function loadOverlayStates(scope: string): Promise<OverlayStateRecord[]> {
  if (!indexedDbAvailable()) {
    const entries = [...volatileOverlayStates.values()].filter((entry) => entry.scope === scope);
    const valid = entries.filter((entry) => validOverlayState(entry, scope));
    for (const entry of entries) if (!valid.includes(entry)) volatileOverlayStates.delete(entry.key);
    return valid;
  }
  const db = await openOverlayStateDatabase();
  try {
    const entries = await overlayStateTransaction<OverlayStateRecord[]>(
      db,
      "readonly",
      (store) => store.index("scope").getAll(scope, MAX_OVERLAY_STATES_PER_SCOPE),
    );
    const valid = entries.filter((entry) => validOverlayState(entry, scope));
    await quarantineOverlayStates(db, scope, entries.filter((entry) => !validOverlayState(entry, scope)));
    return valid;
  } finally { db.close(); }
}

export async function loadOverlayStatePaths(scope: string, paths: readonly string[], reader?: OverlayStateReader): Promise<OverlayStateRecord[]> {
  const keys = new Set(paths.map((path) => overlayStateKey(scope, path)));
  if (!keys.size) return [];
  if (!indexedDbAvailable()) {
    const entries = [...keys]
      .map((key) => volatileOverlayStates.get(key))
      .filter((entry): entry is OverlayStateRecord => !!entry);
    return entries.filter((entry) => keys.has(entry.key) && validOverlayState(entry, scope));
  }
  const read = async (db: IDBDatabase): Promise<OverlayStateRecord[]> => {
    const entries: (OverlayStateRecord | undefined)[] = [];
    const pending = [...keys];
    for (let offset = 0; offset < pending.length; offset += 512) {
      const requests: IDBRequest<unknown>[] = [];
      await runIdbTransaction(db, OVERLAY_STATE_STORE, "readonly", (store) => {
        for (const key of pending.slice(offset, offset + 512)) requests.push(store.get(key));
        return requests;
      });
      entries.push(...requests.map((request) => request.result as OverlayStateRecord | undefined));
    }
    const selected = entries.filter((entry): entry is OverlayStateRecord => !!entry);
    const valid = selected.filter((entry) => keys.has(entry.key) && validOverlayState(entry, scope));
    await quarantineOverlayStates(db, scope, selected.filter((entry) => !validOverlayState(entry, scope)));
    return valid;
  };
  if (reader) return reader.read(read);
  const db = await openOverlayStateDatabase();
  try { return await read(db); } finally { db.close(); }
}

export async function loadOverlayStateBranch(
  scope: string,
  path: string,
  additionalPaths: readonly string[],
  reader?: OverlayStateReader,
): Promise<OverlayStateRecord[]> {
  const target = overlayPathKey(path, true);
  const prefix = `${scope}\0`;
  const exact = new Set(additionalPaths.map((value) => overlayPathKey(value, true)).filter(Boolean));
  if (target) exact.add(target);
  const relevant = (entry: OverlayStateRecord): boolean => {
    if (typeof entry?.key !== "string" || !entry.key.startsWith(prefix)) return false;
    const candidate = entry.key.slice(prefix.length);
    return exact.has(candidate) ||
      (candidate.length > 0 && candidate.length < target.length && target[candidate.length] === "/" && target.startsWith(candidate));
  };
  if (!indexedDbAvailable()) {
    return [...volatileOverlayStates.values()].filter(relevant)
      .filter((entry) => validOverlayState(entry, scope));
  }
  const read = async (db: IDBDatabase): Promise<OverlayStateRecord[]> => {
    const entries = await overlayStateTransaction<OverlayStateRecord[]>(
      db,
      "readonly",
      (store) => store.index("scope").getAll(scope, MAX_OVERLAY_STATES_PER_SCOPE + 1),
    );
    if (entries.length > MAX_OVERLAY_STATES_PER_SCOPE) {
      throw new Error(`overlay state exceeds ${MAX_OVERLAY_STATES_PER_SCOPE} paths; reload with fewer modified extension files`);
    }
    const selected = entries.filter(relevant);
    const valid = selected.filter((entry) => validOverlayState(entry, scope));
    await quarantineOverlayStates(db, scope, selected.filter((entry) => !validOverlayState(entry, scope)));
    return valid;
  };
  if (reader) return reader.read(read);
  const db = await openOverlayStateDatabase();
  try { return await read(db); } finally { db.close(); }
}

export function quarantineOverlayStates(
  db: IDBDatabase,
  scope: string,
  entries: readonly OverlayStateRecord[],
): Promise<void> {
  if (!entries.length) return Promise.resolve();
  return new Promise((resolve, reject) => {
    const tx = db.transaction(OVERLAY_STATE_STORE, "readwrite");
    const store = tx.objectStore(OVERLAY_STATE_STORE);
    for (const entry of entries) {
      const current = store.get(entry.key);
      current.onsuccess = () => {
        if (current.result?.scope === scope && !validOverlayState(current.result, scope)) {
          store.delete(entry.key);
        }
      };
      current.onerror = () => reject(current.error ?? new Error("overlay state request failed"));
    }
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("overlay state transaction failed"));
    tx.onabort = () => reject(tx.error ?? new Error("overlay state transaction aborted"));
  });
}

export async function saveOverlayState(record: OverlayStateRecord, reservation?: string): Promise<void> {
  if (reservation && !indexedDbAvailable()) {
    const current = volatileOverlayStates.get(record.key);
    if (current?.state !== "reserved" || current.reservation !== reservation) {
      throw new Error("overlay state transition was superseded; retry the write");
    }
  }
  volatileOverlayStates.set(record.key, record);
  if (!indexedDbAvailable()) return;
  try {
    const db = await openOverlayStateDatabase();
    try {
      if (reservation) await commitOverlayStateReservation(db, record, reservation);
      else await overlayStateTransaction(db, "readwrite", (store) => store.put(record));
      volatileOverlayStates.delete(record.key);
    } finally { db.close(); }
  } catch (error) {
    volatileOverlayStates.delete(record.key);
    throw error;
  }
}

export type OverlayReservationResult = "reserved" | "existing" | "busy";

export async function reserveOverlayState(
  scope: string,
  path: string,
  reservation: string,
  transition?: Pick<OverlayStateRecord, "transitionState" | "beforeDigest" | "afterDigest">,
): Promise<OverlayReservationResult> {
  const key = overlayStateKey(scope, path);
  const current = volatileOverlayStates.get(key);
  if (current?.state === "reserved" && validOverlayState(current, scope)) {
    if (!overlayReservationExpired(current)) return "busy";
  }
  const record = {
    key,
    scope,
    pathKey: overlayPathKey(path),
    path,
    state: "reserved",
    reservation,
    updatedAt: Date.now(),
    ...transition,
  } satisfies OverlayStateRecord;
  if (!indexedDbAvailable()) {
    const previous = current && validOverlayState(current, scope)
      ? current.state === "reserved"
        ? {
            ...(current.previousState ? { previousState: current.previousState } : {}),
            ...(current.previousPath ? { previousPath: current.previousPath } : {}),
          }
        : { previousState: current.state, previousPath: current.path }
      : {};
    const count = [...volatileOverlayStates.values()].filter((entry) =>
      entry.scope === scope && validOverlayState(entry, scope) && entry.key !== key,
    ).length;
    if (count >= MAX_OVERLAY_STATES_PER_SCOPE) {
      throw new Error(`overlay state exceeds ${MAX_OVERLAY_STATES_PER_SCOPE} paths; reload with fewer modified extension files`);
    }
    volatileOverlayStates.set(key, { ...record, ...previous });
    return "reserved";
  }
  try {
    const db = await openOverlayStateDatabase();
    try {
      const result = await reserveOverlayStateTransaction(db, record);
      if (result === "reserved") volatileOverlayStates.delete(key);
      return result;
    } finally { db.close(); }
  } catch (error) {
    if (error instanceof Error && error.message.startsWith("overlay state exceeds")) throw error;
    throw new Error("durable overlay state storage is unavailable", { cause: error });
  }
}

export async function releaseOverlayStateReservation(
  scope: string,
  path: string,
  reservation: string,
  ignoreFailure = true,
): Promise<void> {
  const key = overlayStateKey(scope, path);
  const volatile = volatileOverlayStates.get(key);
  if (!indexedDbAvailable()) {
    if (volatile?.state !== "reserved" || volatile.reservation !== reservation) return;
    if (volatile.previousState && volatile.previousPath) {
      volatileOverlayStates.set(key, {
        key: volatile.key,
        scope: volatile.scope,
        pathKey: overlayPathKey(volatile.previousPath),
        path: volatile.previousPath,
        state: volatile.previousState,
        updatedAt: Date.now(),
      });
    } else volatileOverlayStates.delete(key);
    return;
  }
  if (volatile?.state === "reserved" && volatile.reservation === reservation) {
    volatileOverlayStates.delete(key);
  }
  try {
    const db = await openOverlayStateDatabase();
    try {
      await releaseOverlayStateReservationTransaction(db, key, reservation);
    } finally { db.close(); }
  } catch (error) {
    if (!ignoreFailure) throw error;
  }
}

export function indexedDbAvailable(): boolean {
  return typeof globalThis.indexedDB !== "undefined";
}

export function overlayReservationExpired(entry: OverlayStateRecord): boolean {
  return entry.state === "reserved" && (entry.updatedAt ?? 0) + OVERLAY_RESERVATION_MS <= Date.now();
}

export function reserveOverlayStateTransaction(
  db: IDBDatabase,
  record: OverlayStateRecord,
): Promise<OverlayReservationResult> {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(OVERLAY_STATE_STORE, "readwrite");
    const store = tx.objectStore(OVERLAY_STATE_STORE);
    let result: OverlayReservationResult = "busy";
    const fail = (error: Error): void => {
      try { tx.abort(); } catch {}
      reject(error);
    };
    const current = store.get(record.key);
    current.onerror = () => fail(current.error ?? new Error("overlay state request failed"));
    current.onsuccess = () => {
      const entry = current.result;
      if (entry && validOverlayState(entry, record.scope)) {
        if (entry.state === "reserved" && !overlayReservationExpired(entry)) return;
        const previous = entry.state === "reserved"
          ? {
              ...(entry.previousState ? { previousState: entry.previousState } : {}),
              ...(entry.previousPath ? { previousPath: entry.previousPath } : {}),
            }
          : { previousState: entry.state, previousPath: entry.path };
        const put = store.put({ ...record, ...previous });
        put.onerror = () => fail(put.error ?? new Error("overlay state request failed"));
        result = "reserved";
        return;
      }
      const entries = store.index("scope").getAll(record.scope, MAX_OVERLAY_STATES_PER_SCOPE + 1);
      entries.onerror = () => fail(entries.error ?? new Error("overlay state request failed"));
      entries.onsuccess = () => {
        const count = entries.result.filter((entry) =>
          validOverlayState(entry, record.scope) && entry.key !== record.key).length;
        if (count >= MAX_OVERLAY_STATES_PER_SCOPE) {
          fail(new Error(`overlay state exceeds ${MAX_OVERLAY_STATES_PER_SCOPE} paths; reload with fewer modified extension files`));
          return;
        }
        const put = store.put(record);
        put.onerror = () => fail(put.error ?? new Error("overlay state request failed"));
        result = "reserved";
      };
    };
    tx.oncomplete = () => resolve(result);
    tx.onerror = () => reject(tx.error ?? new Error("overlay state transaction failed"));
    tx.onabort = () => reject(tx.error ?? new Error("overlay state transaction aborted"));
  });
}

export function commitOverlayStateReservation(
  db: IDBDatabase,
  record: OverlayStateRecord,
  reservation: string,
): Promise<void> {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(OVERLAY_STATE_STORE, "readwrite");
    const store = tx.objectStore(OVERLAY_STATE_STORE);
    const current = store.get(record.key);
    current.onerror = () => reject(current.error ?? new Error("overlay state request failed"));
    current.onsuccess = () => {
      const entry = current.result;
      if (!entry || !validOverlayState(entry, record.scope) || entry.state !== "reserved" || entry.reservation !== reservation) {
        try { tx.abort(); } catch {}
        reject(new Error("overlay state transition was superseded; retry the write"));
        return;
      }
      const put = store.put(record);
      put.onerror = () => reject(put.error ?? new Error("overlay state request failed"));
    };
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("overlay state transaction failed"));
    tx.onabort = () => reject(tx.error ?? new Error("overlay state transaction aborted"));
  });
}

export function releaseOverlayStateReservationTransaction(
  db: IDBDatabase,
  key: string,
  reservation: string,
): Promise<void> {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(OVERLAY_STATE_STORE, "readwrite");
    const store = tx.objectStore(OVERLAY_STATE_STORE);
    const current = store.get(key);
    current.onerror = () => reject(current.error ?? new Error("overlay state request failed"));
    current.onsuccess = () => {
      const entry = current.result as OverlayStateRecord | undefined;
      if (entry?.state !== "reserved" || entry.reservation !== reservation) return;
      if (entry.previousState && entry.previousPath) {
        store.put({
          key: entry.key,
          scope: entry.scope,
          pathKey: overlayPathKey(entry.previousPath),
          path: entry.previousPath,
          state: entry.previousState,
          updatedAt: Date.now(),
        } satisfies OverlayStateRecord);
      } else store.delete(key);
    };
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(tx.error ?? new Error("overlay state transaction failed"));
    tx.onabort = () => reject(tx.error ?? new Error("overlay state transaction aborted"));
  });
}

export function validOverlayState(value: unknown, scope: string): value is OverlayStateRecord {
  const pathKey = overlayPathKey;
  if (!value || typeof value !== "object") return false;
  const entry = value as Partial<OverlayStateRecord>;
  if (
    entry.scope !== scope ||
    typeof entry.key !== "string" ||
    typeof entry.path !== "string" ||
    typeof entry.pathKey !== "string" ||
    (entry.updatedAt !== undefined && (typeof entry.updatedAt !== "number" || !Number.isFinite(entry.updatedAt) || entry.updatedAt < 0)) ||
    (entry.previousState !== undefined && entry.previousState !== "written" && entry.previousState !== "deleted") ||
    (entry.previousPath !== undefined && typeof entry.previousPath !== "string") ||
    (entry.transitionState !== undefined && entry.transitionState !== "written" && entry.transitionState !== "deleted") ||
    (entry.beforeDigest !== undefined && entry.beforeDigest !== null && typeof entry.beforeDigest !== "string") ||
    (entry.afterDigest !== undefined && entry.afterDigest !== null && typeof entry.afterDigest !== "string") ||
    (entry.state !== "written" && entry.state !== "deleted" && entry.state !== "reserved") ||
    (entry.reservation !== undefined && (typeof entry.reservation !== "string" || !entry.reservation))
  ) return false;
  try {
    return entry.pathKey === pathKey(entry.path) &&
      (entry.previousPath === undefined || pathKey(entry.previousPath) === pathKey(entry.path)) &&
      ((entry.previousState === undefined) === (entry.previousPath === undefined)) &&
      ((entry.transitionState === undefined) === (entry.beforeDigest === undefined)) &&
      ((entry.transitionState === undefined) === (entry.afterDigest === undefined)) &&
      (entry.state === "reserved" || entry.transitionState === undefined) &&
      (entry.state !== "reserved" || typeof entry.reservation === "string") &&
      (entry.state !== "reserved" || typeof entry.updatedAt === "number") &&
      entry.key === `${scope}\0${pathKey(entry.path)}`;
  } catch {
    return false;
  }
}

export function committedPreviousOverlayState(state: OverlayStateRecord): OverlayStateRecord {
  if (!state.previousState || !state.previousPath) {
    throw new Error(`overlay state transition for ${state.path} has no previous state`);
  }
  return {
    key: state.key,
    scope: state.scope,
    pathKey: overlayPathKey(state.previousPath),
    path: state.previousPath,
    state: state.previousState,
    updatedAt: Date.now(),
  };
}

export function openOverlayStateDatabase(): Promise<IDBDatabase> {
  return openIdbDatabase(OVERLAY_STATE_DATABASE, {
    version: 1,
    upgrade: ({ database, transaction }) => {
      if (!database.objectStoreNames.contains(OVERLAY_STATE_STORE)) {
        database.createObjectStore(OVERLAY_STATE_STORE, { keyPath: "key" });
      }
      const store = transaction?.objectStore(OVERLAY_STATE_STORE);
      if (!store) return;
      if (!store.indexNames.contains("scope")) store.createIndex("scope", "scope");
      if (!store.indexNames.contains("scopePath")) store.createIndex("scopePath", ["scope", "pathKey"]);
    },
  }).catch((error) => {
    if (error instanceof Error && error.message.includes("is blocked")) {
      throw new Error("overlay state database is blocked", { cause: error });
    }
    throw error;
  });
}

export function overlayStateTransaction<T>(db: IDBDatabase, mode: IDBTransactionMode, op: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  return runIdbTransaction(db, OVERLAY_STATE_STORE, mode, op).then((result) => result as T);
}

export const MAX_INVENTORY_DIRECTORIES = MAX_PROJECT_DIRECTORIES;
export const MAX_INVENTORY_ENTRIES = 20_000;
export { MAX_RESOURCE_DIRECTORIES } from "./resource-limits.js";
export const MAX_RESOURCE_ENTRIES = MAX_RESOURCE_FILES;
export const RESOURCE_ROOTS = new Set(["resources", "sound", "font"]);
