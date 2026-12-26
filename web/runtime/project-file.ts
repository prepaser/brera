import { hasSkippedResourceSegment, isResourceFile, normalizePath, type FileProvider, type ResourceInventory } from "./provider.js";
import { archiveResourceDigests } from "./provider-revision.js";
import { assertFileWriteSize } from "./provider-policy.js";
import { digestBytes, equalBytes } from "./provider-digest.js";
import {
  isWithinDirectory,
  MAX_PROJECT_DIRECTORIES,
  MAX_PROJECT_FILES,
  parentPath,
} from "./project-scan.js";
import { caseFoldPath, foldPath, hasOverlayAncestor } from "./provider-paths.js";
import type { ProviderEntry, ProviderWriteRead } from "./provider-types.js";
import type { SaveHeaderReader } from "./runtime-types.js";
import type { MemoryOverlayBudget, MemoryWriteOverlay } from "./project-types.js";
import { isResourcePath } from "./project-sprite.js";
import {
  caseInsensitiveEntryCandidates,
  orderedCaseInsensitiveEntries,
  selectCaseInsensitiveEntry,
} from "./provider-path-resolution.js";
import {
  createMemoryWriteOverlay,
  memoryOverlayHasDescendant,
  deleteMemoryOverlay,
  removeMemoryOverlayEntry,
  writeMemoryOverlay,
} from "./project-memory-overlay.js";
export { createMemoryWriteOverlay } from "./project-memory-overlay.js";

export async function resolveProviderPathForWrite(
  provider: FileProvider,
  path: string,
  signal?: AbortSignal,
): Promise<string> {
  signal?.throwIfAborted();
  const normalized = normalizePath(path);
  const existing = await resolveProviderPathCaseInsensitive(provider, normalized, false, signal);
  if (existing) return existing;
  const parent = parentPath(normalized);
  if (!parent) return normalized;
  const resolvedParent = await resolveProviderPathCaseInsensitive(provider, parent, true, signal);
  if (!resolvedParent) return normalized;
  return `${resolvedParent}/${normalized.slice(parent.length + 1)}`;
}

async function resolveProviderPathCaseInsensitive(
  provider: FileProvider,
  path: string,
  directory: boolean,
  signal?: AbortSignal,
): Promise<string | null> {
  const list = (provider.listForWrite ?? provider.list).bind(provider);
  let parent = "";
  let requested = "";
  for (const segment of path.split("/")) {
    signal?.throwIfAborted();
    requested = requested ? `${requested}/${segment}` : segment;
    const entries = await list(parent, signal);
    signal?.throwIfAborted();
    const entry = selectCaseInsensitiveEntry(entries, segment, path);
    if (
      !entry ||
      (requested !== path ? !entry.directory : entry.directory !== directory)
    ) return null;
    parent = entry.path;
  }
  return parent;
}

export type DirectoryIndex = Map<string, Map<string, ProviderEntry[]>>;
export const MAX_RETAINED_PREVIOUS = 16 * 1024 * 1024;

interface WriteBudget { remaining: number }

interface PreviousFile {
  readonly path: string;
  readonly data: Uint8Array | string | null;
  readonly receipt?: object;
}

async function matchesPrevious({ data }: PreviousFile, current: Uint8Array | null): Promise<boolean> {
  if (data === null || current === null) return data === current;
  if (typeof data === "string") return await digestBytes(current) === data;
  return equalBytes(data, current);
}

export interface PreparedFileWrite {
  readonly path: string;
  readonly memory: boolean;
  readonly matchCount: number;
  readonly primary: PreviousFile;
  readonly aliases: readonly PreviousFile[];
}

export class PartialFileWriteError extends Error {
  constructor(path: string, cause: unknown) {
    super(`File written but alias cleanup failed for ${path}: ${cause instanceof Error ? cause.message : String(cause)}`, { cause });
  }
}

interface ResolvedProviderPath {
  readonly path: string;
  readonly directory: boolean;
  readonly parent?: string;
  readonly candidates?: readonly { readonly path: string; readonly directory: boolean }[];
}

export interface ProjectFileStoreCallbacks {
  readonly invalidatePath?: (path: string) => void;
  readonly beginResourceMutation?: () => void;
  readonly endResourceMutation?: (committed: boolean) => void | Promise<void>;
}

export class ProjectFileStore {
  readonly #provider: FileProvider;
  readonly #memoryOnly: () => boolean;
  readonly #overlay: Map<string, { path: string; data: Uint8Array }>;
  readonly #deleted: Set<string>;
  readonly #overlayBudget: MemoryOverlayBudget | undefined;
  readonly #resolvedProviderPaths = new Map<string, ResolvedProviderPath>();
  readonly #callbacks: ProjectFileStoreCallbacks;
  #resourceVerification: { readonly digests: ReadonlyMap<string, string>; matches: boolean } | null = null;

  constructor(
    provider: FileProvider,
    memoryOnly: () => boolean,
    overlay: MemoryWriteOverlay = createMemoryWriteOverlay(),
    callbacks: ProjectFileStoreCallbacks = {},
  ) {
    this.#provider = provider;
    this.#memoryOnly = memoryOnly;
    this.#overlay = overlay.files;
    this.#deleted = overlay.deleted;
    this.#overlayBudget = overlay.budget;
    this.#callbacks = callbacks;
  }

  verifyResourceReads(inventory: ResourceInventory): { current(): boolean; close(): void } {
    const verification = { digests: new Map(inventory.files.map(({ path, digest }) => [path, digest])), matches: true };
    this.#resourceVerification = verification;
    return {
      current: () => verification.matches,
      close: () => {
        if (this.#resourceVerification === verification) this.#resourceVerification = null;
      },
    };
  }

  private async readProviderFile(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    const verification = this.#resourceVerification && isResourceFile(path) ? this.#resourceVerification : null;
    try {
      const data = await this.#provider.readFile(path, signal);
      signal?.throwIfAborted();
      if (verification) {
        const digest = data === null ? "missing" : archiveResourceDigests.get(data) ?? await digestBytes(data);
        signal?.throwIfAborted();
        verification.matches &&= digest === (verification.digests.get(path) ?? "missing");
      }
      return data;
    } catch (error) {
      if (verification) verification.matches = false;
      throw error;
    }
  }

  private verifyResourceListing(directory: string, providerDirectory: string | undefined, recursive: boolean, paths: readonly string[]): void {
    const verification = this.#resourceVerification;
    if (!verification?.matches || !isResourceFile(`${directory}/_`)) return;
    const expected = new Set<string>();
    for (const path of verification.digests.keys()) {
      const parent = parentPath(path);
      const within = providerDirectory === undefined
        ? isWithinDirectory(path, directory, recursive)
        : parent === providerDirectory || (recursive && parent.startsWith(`${providerDirectory}/`));
      if (within && !this.hasMemoryShadow(path)) expected.add(path);
    }
    for (const { path } of this.#overlay.values()) {
      if (isResourceFile(path) && isWithinDirectory(path, directory, recursive) &&
        !this.#deleted.has(foldPath(path))) expected.add(path);
    }
    for (const path of paths) {
      if (isResourceFile(path) && !expected.delete(path)) verification.matches = false;
    }
    if (expected.size) verification.matches = false;
  }

  async readFile(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    signal?.throwIfAborted();
    const normalized = normalizePath(path);
    if (hasSigma(normalized)) {
      const memoryPath = await this.resolveSigmaMemoryPath(normalized, false, signal);
      if (memoryPath !== normalized) return this.readFile(memoryPath, signal);
    }
    const key = foldPath(normalized);
    if (this.hasMemoryAncestor(key)) return null;
    if (this.#deleted.has(key)) return null;
    const overlay = this.#overlay.get(key);
    if (overlay) return overlay.data.slice();
    const resolved = await this.resolveProviderPath(normalized, hasSigma(normalized), false, signal);
    if (resolved === null) {
      const verification = this.#resourceVerification;
      if (verification && isResourceFile(normalized)) {
        for (const [candidate, digest] of verification.digests) {
          if (digest !== "missing" && foldPath(candidate) === key) {
            verification.matches = false;
            break;
          }
        }
      }
      return null;
    }
    const data = await this.readProviderFile(resolved, signal);
    if (data) return data;
    const revalidated = await this.resolveProviderPath(normalized, true, false, signal);
    if (revalidated === null || revalidated === resolved) return null;
    return this.readProviderFile(revalidated, signal);
  }

  createSaveHeaderReader(): SaveHeaderReader {
    const scan: DirectoryIndex = new Map();
    return async (path, signal) => {
      const resolved = await this.resolveReadPath(path, signal, true, scan);
      if (!resolved) return null;
      const overlay = this.#overlay.get(foldPath(resolved));
      if (overlay) return overlay.data.slice();
      return this.#provider.openFile
        ? this.#provider.openFile(resolved, signal)
        : this.#provider.readFile(resolved, signal);
    };
  }

  async resolveReadPath(path: string, signal?: AbortSignal, revalidate = false, scan?: DirectoryIndex): Promise<string | null> {
    signal?.throwIfAborted();
    const normalized = normalizePath(path);
    if (hasSigma(normalized)) {
      const memoryPath = await this.resolveSigmaMemoryPath(normalized, false, signal);
      if (memoryPath !== normalized) return this.resolveReadPath(memoryPath, signal, revalidate, scan);
    }
    const key = foldPath(normalized);
    if (this.hasMemoryAncestor(key)) return null;
    if (this.#deleted.has(key)) return null;
    const overlay = this.#overlay.get(key);
    if (overlay) return overlay.path;
    return this.resolveProviderPath(normalized, revalidate || hasSigma(normalized), false, signal, scan);
  }

  async fileExists(path: string, signal?: AbortSignal, scan?: DirectoryIndex): Promise<boolean> {
    const resolved = await this.resolveReadPath(path, signal, true, scan);
    if (!resolved) return false;
    if (this.#overlay.has(foldPath(resolved))) return true;
    return this.#provider.fileExists ? this.#provider.fileExists(resolved, signal) : true;
  }

  cachedReadPath(path: string): string | null | undefined {
    const normalized = normalizePath(path);
    if (hasSigma(normalized)) return undefined;
    const key = foldPath(normalized);
    if (this.hasMemoryAncestor(key) || this.#deleted.has(key)) return null;
    const overlay = this.#overlay.get(key);
    if (overlay) return overlay.path;
    const resolved = this.#resolvedProviderPaths.get(key);
    if (resolved?.path === normalized) return resolved.directory ? null : resolved.path;
    if (this.#provider.kind !== "http") return undefined;
    if (resolved?.parent === parentPath(normalized) && resolved.candidates) {
      const name = normalized.slice(normalized.lastIndexOf("/") + 1);
      const entry = selectCaseInsensitiveEntry(resolved.candidates, name, normalized);
      return entry && !entry.directory ? entry.path : null;
    }
    let parent = "";
    let requested = "";
    for (const segment of normalized.split("/")) {
      requested = requested ? `${requested}/${segment}` : segment;
      const cached = this.#resolvedProviderPaths.get(foldPath(requested));
      if (!cached || cached.parent !== parent) return undefined;
      const entry = cached.candidates ? selectCaseInsensitiveEntry(cached.candidates, segment, normalized) : cached;
      if (!entry || (requested !== normalized ? !entry.directory : entry.directory)) return null;
      parent = entry.path;
    }
    return parent;
  }

  async directoryExists(path: string, signal?: AbortSignal): Promise<boolean> {
    return (await this.resolveDirectory(path, signal)).found;
  }

  private async resolveDirectory(path: string, signal?: AbortSignal) {
    signal?.throwIfAborted();
    let directory = normalizePath(path, true);
    if (hasSigma(directory)) directory = await this.resolveSigmaMemoryPath(directory, true, signal);
    if (directory && this.hasMemoryShadow(directory)) {
      return { directory, providerDirectory: undefined, found: false };
    }
    const memoryFound = directory ? this.hasMemoryDescendant(foldPath(directory)) : this.#overlay.size > 0;
    const parent = parentPath(directory);
    const resolvedParent = parent
      ? await this.resolveProviderPath(parent, true, true, signal)
      : "";
    let providerDirectory: string | undefined;
    if (!directory) providerDirectory = "";
    else if (resolvedParent !== null) {
      const entries = await this.#provider.list(resolvedParent, signal);
      signal?.throwIfAborted();
      const entry = selectCaseInsensitiveEntry(
        entries,
        directory.slice(directory.lastIndexOf("/") + 1),
        directory,
      );
      if (entry?.directory && foldPath(entry.path) === foldPath(directory)) providerDirectory = entry.path;
    }
    const found = !directory || memoryFound || providerDirectory !== undefined;
    return { directory, providerDirectory, found };
  }

  async listFiles(
    path: string,
    recursive: boolean,
    limits: { readonly directories: number; readonly files: number } = {
      directories: MAX_PROJECT_DIRECTORIES,
      files: MAX_PROJECT_FILES,
    },
    signal?: AbortSignal,
    inventory = false,
  ): Promise<{ paths: string[]; found: boolean }> {
    const { directory, providerDirectory, found } = await this.resolveDirectory(path, signal);
    if (!found) {
      this.verifyResourceListing(directory, providerDirectory, recursive, []);
      return { paths: [], found: false };
    }

    const files = new Map<string, string>();
    const overlayKeys = new Set([...this.#overlay.values()].map(({ path: entryPath }) => foldPath(entryPath)));
    const addFile = (entryPath: string, overlay = false): void => {
      if (!overlay && overlayKeys.has(foldPath(entryPath))) return;
      files.set(entryPath, entryPath);
      if (files.size > limits.files) {
        throw new Error(`project resource inventory exceeds ${limits.files} files`);
      }
    };
    const pending = [providerDirectory ?? directory];
    const visited = new Set(pending);
    const reader = inventory && recursive && this.#provider.kind === "zip"
      ? this.#provider.createScanBatch?.({ includeFiles: false, verifyOnly: true }) ?? this.#provider
      : this.#provider;
    let directories = 0;
    while (pending.length) {
      signal?.throwIfAborted();
      const current = pending.pop() ?? "";
      const entries = await reader.list(current, signal);
      signal?.throwIfAborted();
      const candidatesByName = new Map<string, { path: string; directory: boolean }[]>();
      for (const entry of entries) {
        if (entry.invalidUtf8 || (entry.literalBackslash && (entry.directory || inventory))) continue;
        const normalized = normalizePath(entry.path);
        if (inventory && (entry.directory ? hasSkippedResourceSegment(normalized) : !isResourceFile(normalized))) continue;
        if (this.#deleted.has(foldPath(normalized))) continue;
        const name = caseFoldPath(normalized.slice(normalized.lastIndexOf("/") + 1));
        const candidates = candidatesByName.get(name) ?? [];
        candidates.push({ path: normalized, directory: entry.directory });
        candidatesByName.set(name, candidates);
      }
      for (const entry of entries) {
        signal?.throwIfAborted();
        if (entry.invalidUtf8 || (entry.literalBackslash && (entry.directory || inventory))) continue;
        const normalized = normalizePath(entry.path);
        if (inventory && (entry.directory ? hasSkippedResourceSegment(normalized) : !isResourceFile(normalized))) continue;
        if (this.#deleted.has(foldPath(normalized))) continue;
        const candidates = candidatesByName.get(
          caseFoldPath(normalized.slice(normalized.lastIndexOf("/") + 1)),
        );
        this.#resolvedProviderPaths.set(foldPath(normalized), {
          path: normalized,
          directory: entry.directory,
          parent: current,
          ...(candidates ? { candidates } : {}),
        });
        if (entry.directory) {
          if (this.hasMemoryShadow(normalized)) continue;
          const key = normalized;
          if (recursive && !visited.has(key)) {
            directories += 1;
            if (directories > limits.directories) {
              throw new Error(`project resource inventory exceeds ${limits.directories} directories`);
            }
            visited.add(key);
            pending.push(normalized);
          }
        } else {
          addFile(normalized);
        }
      }
    }
    signal?.throwIfAborted();
    for (const { path: entryPath } of this.#overlay.values()) {
      if (
        !this.#deleted.has(foldPath(entryPath)) &&
        (!inventory || isResourceFile(entryPath)) &&
        isWithinDirectory(entryPath, directory, recursive)
      ) {
        addFile(entryPath, true);
      }
    }
    const paths = [...files.values()].sort((left, right) => left.localeCompare(right));
    this.verifyResourceListing(directory, providerDirectory, recursive, paths);
    return { paths, found: true };
  }

  async writeFile(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    const normalized = normalizePath(path);
    this.#callbacks.invalidatePath?.(normalized);
    const resource = isResourcePath(normalized);
    const key = foldPath(normalized);
    if (this.#memoryOnly()) {
      await this.withResourceMutation(resource, async () => {
        assertFileWriteSize(normalized, data);
        signal?.throwIfAborted();
        const target = hasSigma(normalized) ? await this.resolveSigmaMemoryPath(normalized, false, signal) : normalized;
        await this.assertFileTarget(target, signal);
        if (hasSigma(normalized) && !await this.sameSigmaMemoryPath(normalized, target, signal)) {
          throw new Error(`${normalized} changed during memory operation; retry`);
        }
        writeMemoryOverlay(this.#overlay, this.#deleted, foldPath(target), target, data, this.#overlayBudget);
      });
      return;
    }
    this.assertOverlayFileTarget(normalized);
    let committed = false;
    await this.withResourceMutation(resource, async () => {
      const { matches, resolved } = await this.writeTarget(normalized, signal);
      this.assertSigmaShadow(normalized, resolved);
      signal?.throwIfAborted();
      try {
        await (this.#provider.writeFileAtomic?.(resolved, data, signal) ??
          this.#provider.writeFile(resolved, data, signal));
        committed = true;
        removeMemoryOverlayEntry(this.#overlay, this.#deleted, foldPath(resolved), this.#overlayBudget);
        signal?.throwIfAborted();
        await this.deleteProviderPaths(matches.filter((candidate) => candidate !== resolved), signal);
        this.#resolvedProviderPaths.set(key, {
          path: resolved,
          directory: false,
          parent: parentPath(resolved),
          candidates: [{ path: resolved, directory: false }],
        });
      } catch (error) {
        this.#resolvedProviderPaths.delete(key);
        throw error;
      } finally {
        this.#provider.releaseFileWriteOwnership?.(resolved, data);
      }
    }, () => committed, () => committed);
  }

  private readWriteTarget(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    return this.#provider.readFileForWrite?.(path, signal) ?? this.#provider.readFile(path, signal);
  }

  private async readPrimary(path: string, signal?: AbortSignal): Promise<ProviderWriteRead> {
    if (this.#provider.readFileForWriteWithReceipt) return this.#provider.readFileForWriteWithReceipt(path, signal);
    return { data: await this.readWriteTarget(path, signal) };
  }

  private async verifyAlias(alias: PreviousFile, signal?: AbortSignal): Promise<Uint8Array> {
    const current = await this.readWriteTarget(alias.path, signal);
    if (!current || !await matchesPrevious(alias, current)) throw new Error(`File alias changed: ${alias.path}`);
    return current;
  }

  async prepareWrite(
    path: string,
    budget: WriteBudget = { remaining: MAX_RETAINED_PREVIOUS },
    signal?: AbortSignal,
    scan?: DirectoryIndex,
  ): Promise<PreparedFileWrite> {
    signal?.throwIfAborted();
    const normalized = normalizePath(path);
    await this.assertFileTarget(normalized, signal, scan);
    const memory = this.#memoryOnly();
    const { matches, resolved } = memory
      ? { matches: [], resolved: await this.resolveSigmaMemoryPath(normalized, false, signal) }
      : await this.writeTarget(normalized, signal, scan);
    const retain = async (path: string, file: ProviderWriteRead): Promise<PreviousFile> => {
      if (!file.data) return { path, data: null };
      if (file.data.byteLength > budget.remaining) return { path, data: await digestBytes(file.data) };
      budget.remaining -= file.data.byteLength;
      return { ...file, path };
    };
    const primary = await retain(resolved, memory ? { data: await this.readFile(resolved, signal) } : await this.readPrimary(resolved, signal));
    const aliases: PreviousFile[] = [];
    for (const alias of matches) {
      if (alias === resolved) continue;
      const data = await this.readWriteTarget(alias, signal);
      if (!data) throw new Error(`File changed during preparation: ${alias}`);
      aliases.push(await retain(alias, { data }));
    }
    return { path: normalized, memory, matchCount: matches.length, primary, aliases };
  }

  async writePreparedFile(data: Uint8Array, prepared: PreparedFileWrite, signal?: AbortSignal): Promise<boolean> {
    signal?.throwIfAborted();
    const normalized = prepared.path;
    if (prepared.memory !== this.#memoryOnly()) throw new Error(`File destination changed: ${normalized}`);
    this.#callbacks.invalidatePath?.(normalized);
    const resource = isResourcePath(normalized);
    const key = foldPath(normalized);
    if (prepared.memory) {
      assertFileWriteSize(normalized, data);
      return this.withResourceMutation(resource, async () => {
        const target = prepared.primary.path;
        await this.assertFileTarget(target, signal);
        if (!await matchesPrevious(prepared.primary, await this.readFile(target, signal))) return false;
        if (hasSigma(normalized) && !await this.sameSigmaMemoryPath(normalized, target, signal)) return false;
        signal?.throwIfAborted();
        writeMemoryOverlay(this.#overlay, this.#deleted, foldPath(target), target, data, this.#overlayBudget);
        return true;
      }, committed => committed);
    }
    this.assertOverlayFileTarget(normalized);
    let committed = false;
    return this.withResourceMutation(resource, async () => {
      const { matches, resolved } = await this.writeTarget(normalized, signal);
      this.assertSigmaShadow(normalized, resolved);
      if (matches.length > 1 || prepared.aliases.length) {
        const paths = new Set(matches);
        if (resolved !== prepared.primary.path || paths.size !== prepared.aliases.length + 1 ||
          prepared.aliases.some(alias => !paths.has(alias.path))) throw new Error(`File aliases changed: ${normalized}`);
        if (!this.#provider.deleteFileIfUnchanged) throw new Error(`conditional alias cleanup is unavailable for ${normalized}`);
        for (const alias of prepared.aliases) await this.verifyAlias(alias, signal);
      } else if (matches.length !== prepared.matchCount || foldPath(resolved) !== foldPath(prepared.primary.path)) {
        return false;
      }
      let expected: Uint8Array | null;
      let receipt = prepared.primary.receipt;
      if (typeof prepared.primary.data === "string" || resolved !== prepared.primary.path) {
        const current = await this.readPrimary(resolved, signal);
        if (!await matchesPrevious(prepared.primary, current.data)) return false;
        expected = current.data;
        receipt = current.receipt;
      } else {
        expected = prepared.primary.data;
      }
      try {
        const written = expected === null
          ? await this.#provider.writeFileIfMissing?.(resolved, data, signal)
          : await this.#provider.writeFileIfUnchanged?.(resolved, data, expected, signal, receipt);
        if (written === undefined) throw new Error(`conditional writes are unavailable for ${normalized}`);
        if (!written) return false;
        committed = true;
        removeMemoryOverlayEntry(this.#overlay, this.#deleted, foldPath(resolved), this.#overlayBudget);
        const errors: unknown[] = [];
        for (const alias of prepared.aliases) {
          try {
            const expected = alias.data instanceof Uint8Array ? alias.data : await this.verifyAlias(alias, signal);
            if (!await this.#provider.deleteFileIfUnchanged!(alias.path, expected, signal)) throw new Error(`File alias changed: ${alias.path}`);
          } catch (error) { errors.push(error); }
        }
        if (errors.length) throw new PartialFileWriteError(normalized, errors[0]);
        this.#resolvedProviderPaths.set(key, {
          path: resolved, directory: false, parent: parentPath(resolved),
          candidates: [{ path: resolved, directory: false }],
        });
        return true;
      } catch (error) {
        this.#resolvedProviderPaths.delete(key);
        throw error;
      } finally {
        this.#provider.releaseFileWriteOwnership?.(resolved, data);
      }
    }, () => committed, () => committed);
  }

  async deleteFile(path: string, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    const normalized = normalizePath(path);
    this.#callbacks.invalidatePath?.(normalized);
    const resource = isResourcePath(normalized);
    const key = foldPath(normalized);
    if (this.#memoryOnly()) {
      await this.withResourceMutation(resource, async () => {
        signal?.throwIfAborted();
        const target = hasSigma(normalized) ? await this.resolveSigmaMemoryPath(normalized, false, signal) : normalized;
        await this.assertFileTarget(target, signal);
        if (hasSigma(normalized) && !await this.sameSigmaMemoryPath(normalized, target, signal)) {
          throw new Error(`${normalized} changed during memory operation; retry`);
        }
        deleteMemoryOverlay(this.#overlay, this.#deleted, foldPath(target), this.#overlayBudget);
      });
      return;
    }
    this.assertOverlayFileTarget(normalized);
    let committed = false;
    await this.withResourceMutation(resource, async () => {
      let matches = await this.resolveProviderMatches(normalized, signal);
      if (!matches.length && await this.resolveReadPath(normalized, signal) !== null) {
        matches = [await this.resolveWritePath(normalized, signal)];
      }
      if (matches[0]) this.assertSigmaShadow(normalized, matches[0]);
      signal?.throwIfAborted();
      try {
        await this.deleteProviderPaths(matches, signal, () => {
          committed = true;
          removeMemoryOverlayEntry(this.#overlay, this.#deleted, foldPath(matches[0]!), this.#overlayBudget);
        });
        removeMemoryOverlayEntry(this.#overlay, this.#deleted, key, this.#overlayBudget);
        committed = true;
      } finally {
        this.#resolvedProviderPaths.delete(key);
      }
    }, () => committed, () => committed);
  }

  snapshotResolvedPaths(): Map<string, ResolvedProviderPath> {
    return new Map(this.#resolvedProviderPaths);
  }

  restoreResolvedPaths(
    paths: ReadonlyMap<string, ResolvedProviderPath>,
  ): void {
    this.#resolvedProviderPaths.clear();
    for (const [key, entry] of paths) this.#resolvedProviderPaths.set(key, entry);
  }

  clearResolvedPaths(): void {
    this.#resolvedProviderPaths.clear();
  }

  private async deleteProviderPaths(
    paths: readonly string[],
    signal?: AbortSignal,
    onDeleted: () => void = () => {},
  ): Promise<void> {
    const errors: unknown[] = [];
    for (const path of paths) {
      signal?.throwIfAborted();
      try {
        await this.#provider.deleteFile(path, signal);
        onDeleted();
      } catch (error) { errors.push(error); }
    }
    if (errors.length) throw errors[0];
  }

  private async withResourceMutation<T>(
    resource: boolean,
    operation: () => Promise<T>,
    committed: (result: T) => boolean = () => true,
    committedOnError: () => boolean = () => false,
  ): Promise<T> {
    if (!resource) return operation();
    this.#callbacks.beginResourceMutation?.();
    let result: T;
    try {
      result = await operation();
    } catch (error) {
      await this.#callbacks.endResourceMutation?.(committedOnError());
      throw error;
    }
    await this.#callbacks.endResourceMutation?.(committed(result));
    return result;
  }

  private async directoryCandidates(parent: string, segment: string, signal?: AbortSignal, scan?: DirectoryIndex): Promise<ProviderEntry[]> {
    if (!scan) return caseInsensitiveEntryCandidates(await this.#provider.list(parent, signal), segment);
    let index = scan.get(parent);
    if (!index) {
      const entries = await this.#provider.list(parent, signal);
      signal?.throwIfAborted();
      index = new Map();
      for (const entry of entries) {
        const name = caseFoldPath(entry.path.slice(entry.path.lastIndexOf("/") + 1));
        const group = index.get(name);
        if (group) group.push(entry);
        else index.set(name, [entry]);
      }
      scan.set(parent, index);
    }
    return index.get(caseFoldPath(segment)) ?? [];
  }

  private async resolveProviderPath(
    path: string,
    revalidate = false,
    directory = false,
    signal?: AbortSignal,
    scan?: DirectoryIndex,
  ): Promise<string | null> {
    signal?.throwIfAborted();
    const resolvedPath = this.#resolvedProviderPaths.get(foldPath(path));
    if (resolvedPath && resolvedPath.path === path && !revalidate) {
      return resolvedPath.directory === directory ? resolvedPath.path : null;
    }
    let parent = "";
    let requested = "";
    for (const segment of path.split("/")) {
      requested = requested ? `${requested}/${segment}` : segment;
      const key = foldPath(requested);
      const cached = this.#resolvedProviderPaths.get(key);
      // Mutable directories can gain an exact match after a case-insensitive hit.
      if (!revalidate && cached?.parent === parent && (cached.path === requested || this.#provider.kind === "http")) {
        const entry = cached.candidates ? selectCaseInsensitiveEntry(cached.candidates, segment, path) : cached;
        if (!entry || entry.directory !== (requested !== path || directory)) return null;
        parent = entry.path;
        continue;
      }
      const candidates = await this.directoryCandidates(parent, segment, signal, scan);
      signal?.throwIfAborted();
      const entry = selectCaseInsensitiveEntry(candidates, segment, path);
      if (
        !entry ||
        (requested !== path
          ? !entry.directory
          : entry.directory !== directory)
      ) return null;
      parent = entry.path;
      this.#resolvedProviderPaths.set(key, {
        path: parent,
        directory: entry.directory,
        parent: parentPath(parent),
        candidates: candidates.map((candidate) => ({
          path: normalizePath(candidate.path),
          directory: candidate.directory,
        })),
      });
    }
    return parent;
  }

  private hasMemoryAncestor(key: string): boolean {
    return hasOverlayAncestor(key, this.#overlay, this.#deleted);
  }

  private async resolveSigmaMemoryPath(path: string, directory: boolean, signal?: AbortSignal): Promise<string> {
    if (!hasSigma(path)) return path;
    const key = foldPath(path);
    if (this.hasMemoryAncestor(key) || this.#deleted.has(key) || (!directory && this.#overlay.get(key)?.path === path)) return path;
    if (!this.#overlay.size && !this.#deleted.size) {
      if (!directory && !this.#memoryOnly()) return path;
      const resolved = await this.resolveProviderPath(path, true, directory, signal);
      return resolved ?? (directory ? path : resolveProviderPathForWrite(this.#provider, path, signal));
    }
    if (path.split("/").length > 64) return this.resolveDeepSigmaMemoryPath(path, directory, signal);
    const parent = parentPath(path);
    if (parent) {
      const resolvedParent = await this.resolveSigmaMemoryPath(parent, true, signal);
      if (resolvedParent !== parent) {
        return this.resolveSigmaMemoryPath(`${resolvedParent}/${path.slice(parent.length + 1)}`, directory, signal);
      }
    }
    const resolved = await this.resolveProviderPath(path, true, directory, signal);
    if (resolved === path) return path;
    const candidates = new Map<string, string>();
    if (resolved) candidates.set(foldPath(resolved), resolved);
    const depth = path.split("/").length;
    const expected = caseFoldPath(path);
    for (const entry of this.#overlay.values()) {
      const parts = entry.path.split("/");
      if (directory && parts.length <= depth) continue;
      const candidate = directory ? parts.slice(0, depth).join("/") : entry.path;
      if (caseFoldPath(candidate) !== expected) continue;
      if (foldPath(parentPath(candidate)) !== foldPath(parent)) continue;
      if (candidate === path) return path;
      candidates.set(foldPath(candidate), candidate);
    }
    if (candidates.size > 1) throw new Error(`${path} has ambiguous case-insensitive matches`);
    return candidates.values().next().value ?? path;
  }

  private async resolveDeepSigmaMemoryPath(path: string, directory: boolean, signal?: AbortSignal): Promise<string> {
    const parts = path.split("/");
    const expected = caseFoldPath(path);
    const resolved = await this.resolveProviderPath(path, true, directory, signal);
    if (resolved === path) return path;
    const candidates = new Map<string, string>();
    if (resolved) candidates.set(foldPath(resolved), resolved);
    let depth = 0;
    const parents = new Map<string, string>();
    for (const entry of this.#overlay.values()) {
      const source = entry.path.split("/");
      if (!directory || source.length > parts.length) {
        const candidate = directory ? source.slice(0, parts.length).join("/") : entry.path;
        if (caseFoldPath(candidate) === expected) {
          if (candidate === path) return path;
          candidates.set(foldPath(candidate), candidate);
        }
      }
      let index = 0;
      const end = Math.min(parts.length - 1, source.length - 1);
      while (index < end && caseFoldPath(parts[index]!) === caseFoldPath(source[index]!)) index += 1;
      if (index > depth) { depth = index; parents.clear(); }
      if (index && index === depth) {
        const parent = source.slice(0, index).join("/");
        parents.set(foldPath(parent), parent);
      }
    }
    if (candidates.size > 1) throw new Error(`${path} has ambiguous case-insensitive matches`);
    const candidate = candidates.values().next().value;
    if (candidate) return this.preserveDeepSigmaBranch(path, candidate, signal);
    if (!depth) return directory ? path : resolveProviderPathForWrite(this.#provider, path, signal);
    const requested = parts.slice(0, depth).join("/");
    const physical = await this.resolveProviderPath(requested, true, true, signal);
    if (physical === requested || parents.has(foldPath(requested))) {
      return `${requested}/${parts.slice(depth).join("/")}`;
    }
    if (physical) parents.set(foldPath(physical), physical);
    if (parents.size > 1) throw new Error(`${path} has ambiguous case-insensitive matches`);
    const parent = parents.values().next().value ?? requested;
    return this.preserveDeepSigmaBranch(path, `${parent}/${parts.slice(depth).join("/")}`, signal);
  }

  private async preserveDeepSigmaBranch(path: string, candidate: string, signal?: AbortSignal): Promise<string> {
    const requestedParts = path.split("/");
    const candidateParts = candidate.split("/");
    for (let index = 0; index < requestedParts.length - 1; index += 1) {
      if (foldPath(requestedParts[index]!) === foldPath(candidateParts[index] ?? "")) continue;
      const prefix = requestedParts.slice(0, index + 1).join("/");
      const physical = await this.resolveProviderPath(prefix, true, true, signal);
      const requestedBranch = [...candidateParts.slice(0, index), ...requestedParts.slice(index)].join("/");
      if (physical && foldPath(physical.slice(physical.lastIndexOf("/") + 1)) === foldPath(requestedParts[index]!)) return requestedBranch;
      const key = foldPath([...candidateParts.slice(0, index), requestedParts[index]!].join("/"));
      for (const entry of this.#overlay.values()) {
        if (foldPath(entry.path).startsWith(`${key}/`)) return requestedBranch;
      }
      if (!physical) break;
    }
    return candidate;
  }

  private assertSigmaShadow(path: string, resolved: string): void {
    const requested = foldPath(path);
    if (requested !== foldPath(resolved) && (this.#overlay.has(requested) || this.#deleted.has(requested))) {
      throw new Error(`${path} has ambiguous case-insensitive matches`);
    }
  }

  private async sameSigmaMemoryPath(path: string, target: string, signal?: AbortSignal): Promise<boolean> {
    return foldPath(await this.resolveSigmaMemoryPath(path, false, signal)) === foldPath(target);
  }

  private hasMemoryShadow(key: string): boolean {
    key = foldPath(key);
    return this.#overlay.has(key) || this.#deleted.has(key) || this.hasMemoryAncestor(key);
  }

  private hasMemoryDescendant(key: string): boolean {
    return memoryOverlayHasDescendant(this.#overlay, key);
  }

  private assertOverlayFileTarget(normalized: string): void {
    const key = foldPath(normalized);
    if (this.hasMemoryAncestor(key) || this.hasMemoryDescendant(key)) {
      throw fileTypeMismatch(normalized);
    }
  }

  async assertFileTarget(path: string, signal?: AbortSignal, scan?: DirectoryIndex): Promise<void> {
    this.assertOverlayFileTarget(path);
    if (!scan && this.#provider.checkFileTarget) {
      const valid = await this.#provider.checkFileTarget(path, signal);
      if (valid === false) throw fileTypeMismatch(path);
      if (valid === true) return;
    }
    let parent = "";
    const parts = path.split("/");
    for (const [index, segment] of parts.entries()) {
      signal?.throwIfAborted();
      const candidates = await this.directoryCandidates(parent, segment, signal, scan);
      signal?.throwIfAborted();
      const entry = selectCaseInsensitiveEntry(candidates, segment, path);
      if (!entry) return;
      if (entry.directory !== (index < parts.length - 1)) throw fileTypeMismatch(path);
      parent = entry.path;
    }
  }

  private async resolveWritePath(path: string, signal?: AbortSignal, scan?: DirectoryIndex): Promise<string> {
    if (scan && !this.#provider.listForWrite) {
      const parent = parentPath(path);
      if (!parent) return path;
      const resolved = await this.resolveProviderPath(parent, true, true, signal, scan);
      return resolved ? `${resolved}/${path.slice(parent.length + 1)}` : path;
    }
    return resolveProviderPathForWrite(this.#provider, path, signal);
  }

  private async writeTarget(path: string, signal?: AbortSignal, scan?: DirectoryIndex) {
    const unique = await this.#provider.resolveUniqueWritePath?.(path, signal);
    if (unique) return { matches: [], resolved: unique };
    const matches = await this.resolveProviderMatches(path, signal, scan);
    return { matches, resolved: matches[0] ?? await this.resolveWritePath(path, signal, scan) };
  }

  private async resolveProviderMatches(path: string, signal?: AbortSignal, scan?: DirectoryIndex): Promise<string[]> {
    const parent = parentPath(path);
    const resolvedParent = parent
      ? scan && !this.#provider.listForWrite
        ? await this.resolveProviderPath(parent, true, true, signal, scan)
        : await resolveProviderPathCaseInsensitive(this.#provider, parent, true, signal)
      : "";
    if (parent && !resolvedParent) return [];
    const listingParent = resolvedParent ?? "";
    const name = path.slice(parent.length + (parent ? 1 : 0));
    const list = (this.#provider.listForWrite ?? this.#provider.list).bind(this.#provider);
    const entries = scan && !this.#provider.listForWrite
      ? await this.directoryCandidates(listingParent, name, signal, scan)
      : await list(listingParent, signal);
    signal?.throwIfAborted();
    return orderedCaseInsensitiveEntries(entries, name, path)
      .filter((entry) => !entry.directory)
      .map((entry) => entry.path);
  }
}

function hasSigma(value: string): boolean {
  return /[\u03a3\u03c2\u03c3]/u.test(value);
}

function fileTypeMismatch(path: string): Error {
  const error = new Error(`${path} conflicts with an existing file or directory`);
  error.name = "TypeMismatchError";
  return error;
}
