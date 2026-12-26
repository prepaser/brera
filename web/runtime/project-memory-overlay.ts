import type {
  MemoryOverlayBudget,
  MemoryOverlayListener,
  MemoryWriteOverlay,
} from "./project-types.js";
import { foldPath } from "./provider-paths.js";

export const MAX_MEMORY_OVERLAY_BYTES = 512 * 1024 * 1024;
export const MAX_MEMORY_OVERLAY_ENTRIES = 20_000;
export const MAX_MEMORY_OVERLAY_BUDGET_BYTES = 1024 * 1024 * 1024;
export const MAX_MEMORY_OVERLAY_BUDGET_ENTRIES = 100_000;

const trustedFiles = new WeakSet<object>();
const MAX_PREFIX_INDEX_CHARS = 4 * 1024 * 1024;

class OverlayFiles extends Map<string, { path: string; data: Uint8Array }> {
  #bytes = 0;
  #untrusted = 0;
  #prefixChars = 0;
  #prefixes = new Map<string, number>();
  #indexed = true;

  override set(key: string, file: { path: string; data: Uint8Array }): this {
    const old = this.get(key);
    if (old) this.removeBytes(old);
    else this.updatePrefixes(key, 1);
    super.set(key, file);
    if (trustedFiles.has(file)) this.#bytes += file.data.byteLength;
    else this.#untrusted += 1;
    return this;
  }

  override delete(key: string): boolean {
    const old = this.get(key);
    if (!old) return false;
    this.removeBytes(old);
    this.updatePrefixes(key, -1);
    return super.delete(key);
  }

  override clear(): void {
    super.clear();
    this.#bytes = 0;
    this.#untrusted = 0;
    this.#prefixChars = 0;
    this.#prefixes.clear();
    this.#indexed = true;
  }

  bytes(): number | null {
    return this.#untrusted ? null : this.#bytes;
  }

  hasDescendant(key: string): boolean {
    if (this.#indexed) return this.#prefixes.has(key);
    const prefix = `${key}/`;
    for (const candidate of this.keys()) if (candidate.startsWith(prefix)) return true;
    return false;
  }

  private removeBytes(file: { data: Uint8Array }): void {
    if (trustedFiles.has(file)) this.#bytes -= file.data.byteLength;
    else this.#untrusted -= 1;
  }

  private updatePrefixes(key: string, delta: number): void {
    if (!this.#indexed) return;
    for (let index = key.indexOf("/"); index >= 0; index = key.indexOf("/", index + 1)) {
      const prefix = key.slice(0, index);
      const current = this.#prefixes.get(prefix) ?? 0;
      const next = current + delta;
      if (next === 0) {
        this.#prefixes.delete(prefix);
        this.#prefixChars -= prefix.length;
      } else if (current === 0) {
        this.#prefixChars += prefix.length;
        if (this.#prefixChars > MAX_PREFIX_INDEX_CHARS) {
          this.#prefixes.clear();
          this.#prefixChars = 0;
          this.#indexed = false;
          return;
        }
        this.#prefixes.set(prefix, next);
      } else {
        this.#prefixes.set(prefix, next);
      }
    }
  }
}

function storedFile(path: string, data: Uint8Array): { path: string; data: Uint8Array } {
  const file = Object.freeze({ path, data });
  trustedFiles.add(file);
  return file;
}

export function isOwnedMemoryOverlayFile(file: { path: string; data: Uint8Array }): boolean {
  return trustedFiles.has(file);
}

function overlayBytes(files: Map<string, { path: string; data: Uint8Array }>): number {
  const indexed = files instanceof OverlayFiles ? files.bytes() : null;
  if (indexed !== null) return indexed;
  let bytes = 0;
  for (const file of files.values()) bytes += file.data.byteLength;
  return bytes;
}

export function memoryOverlayHasDescendant(files: Map<string, { path: string; data: Uint8Array }>, key: string): boolean {
  if (files instanceof OverlayFiles) return files.hasDescendant(key);
  const prefix = `${key}/`;
  for (const candidate of files.keys()) if (candidate.startsWith(prefix)) return true;
  return false;
}

const memoryOverlayListenerSets = new WeakMap<
  MemoryWriteOverlay,
  Set<MemoryOverlayListener>
>();

class MemoryOverlayBudgetImpl implements MemoryOverlayBudget {
  readonly maxBytes: number;
  readonly maxEntries: number;
  #usedBytes = 0;
  #usedEntries = 0;

  constructor(maxBytes: number, maxEntries: number) {
    this.maxBytes = maxBytes;
    this.maxEntries = maxEntries;
  }

  get usedBytes(): number {
    return this.#usedBytes;
  }

  get usedEntries(): number {
    return this.#usedEntries;
  }

  adjust(bytes: number, entries: number): void {
    if (!Number.isSafeInteger(bytes) || !Number.isSafeInteger(entries)) {
      throw new RangeError("memory-only overlay budget delta must be an integer");
    }
    const nextBytes = this.#usedBytes + bytes;
    const nextEntries = this.#usedEntries + entries;
    if (nextBytes < 0 || nextEntries < 0) {
      throw new Error("memory-only overlay budget accounting underflow");
    }
    if (nextBytes > this.maxBytes) {
      throw new Error(`memory-only overlay budget exceeds ${formatBytes(this.maxBytes)}`);
    }
    if (nextEntries > this.maxEntries) {
      throw new Error(`memory-only overlay budget exceeds ${this.maxEntries} entries`);
    }
    this.#usedBytes = nextBytes;
    this.#usedEntries = nextEntries;
  }
}

export function createMemoryOverlayBudget(
  maxBytes = MAX_MEMORY_OVERLAY_BUDGET_BYTES,
  maxEntries = MAX_MEMORY_OVERLAY_BUDGET_ENTRIES,
): MemoryOverlayBudget {
  if (!Number.isSafeInteger(maxBytes) || maxBytes <= 0) throw new RangeError("memory overlay byte budget must be positive");
  if (!Number.isSafeInteger(maxEntries) || maxEntries <= 0) throw new RangeError("memory overlay entry budget must be positive");
  return new MemoryOverlayBudgetImpl(maxBytes, maxEntries);
}

export function createMemoryWriteOverlay(budget?: MemoryOverlayBudget): MemoryWriteOverlay {
  const overlay: MemoryWriteOverlay = {
    files: new OverlayFiles(),
    deleted: new Set<string>(),
    ...(budget ? { budget } : {}),
  };
  memoryOverlayListenerSets.set(overlay, new Set());
  return overlay;
}

export class ProjectMemoryOverlays {
  readonly #projects = new Map<string, MemoryWriteOverlay>();

  constructor(private readonly budget = createMemoryOverlayBudget()) {}

  prepare(identity: string, fresh: boolean) {
    const existing = fresh ? undefined : this.#projects.get(identity);
    const overlay = existing ?? createMemoryWriteOverlay(this.budget);
    let pending = !existing;
    return {
      overlay,
      commit: () => {
        if (!pending) return;
        this.release(identity);
        this.#projects.set(identity, overlay);
        pending = false;
      },
      abort: () => {
        if (!pending) return;
        replaceMemoryWriteOverlay(overlay, new Map(), new Set());
        pending = false;
      },
    };
  }

  release(identity: string): void {
    const previous = this.#projects.get(identity);
    if (!previous) return;
    replaceMemoryWriteOverlay(previous, new Map(), new Set());
    this.#projects.delete(identity);
  }
}

export function memoryOverlayListeners(
  overlay: MemoryWriteOverlay,
): Set<MemoryOverlayListener> {
  let listeners = memoryOverlayListenerSets.get(overlay);
  if (listeners) return listeners;
  listeners = new Set<MemoryOverlayListener>();
  memoryOverlayListenerSets.set(overlay, listeners);
  return listeners;
}

export function memoryOverlayUsage(
  overlay: Pick<MemoryWriteOverlay, "files" | "deleted">,
): { readonly bytes: number; readonly entries: number } {
  return { bytes: overlayBytes(overlay.files), entries: overlay.files.size + overlay.deleted.size };
}

export function replaceMemoryWriteOverlay(
  overlay: MemoryWriteOverlay,
  files: ReadonlyMap<string, { readonly path: string; readonly data: Uint8Array }>,
  deleted: ReadonlySet<string>,
): void {
  const replacement = prepareMemoryWriteOverlayReplacement(overlay, files, deleted);
  try {
    replacement.commit();
  } finally {
    replacement.rollback();
  }
}

export function prepareMemoryWriteOverlayReplacement(
  overlay: MemoryWriteOverlay,
  files: ReadonlyMap<string, { readonly path: string; readonly data: Uint8Array }>,
  deleted: ReadonlySet<string>,
): { commit(): void; rollback(): void } {
  let nextBytes = 0;
  const normalizedFiles = new Map<string, { readonly path: string; readonly data: Uint8Array }>();
  for (const [key, file] of files) {
    const normalizedKey = key === file.path.toLowerCase() ? foldPath(file.path) : key;
    if (deleted.has(key) || deleted.has(normalizedKey) || normalizedFiles.has(normalizedKey)) {
      throw new Error(`memory-only overlay contains a duplicate or deleted file for ${key}`);
    }
    normalizedFiles.set(normalizedKey, file);
    nextBytes += file.data.byteLength;
  }
  const current = memoryOverlayUsage(overlay);
  const nextEntries = normalizedFiles.size + deleted.size;
  assertMemoryOverlayCapacity(nextBytes, nextEntries);
  const changedPaths = new Map<string, string>();
  for (const [key, file] of overlay.files) changedPaths.set(key, file.path);
  for (const [key, file] of normalizedFiles) changedPaths.set(key, file.path);
  for (const key of overlay.deleted) changedPaths.set(key, key);
  for (const key of deleted) changedPaths.set(key, key);
  const deltaBytes = nextBytes - current.bytes;
  const deltaEntries = nextEntries - current.entries;
  const previousFiles = new Map(overlay.files);
  const previousDeleted = new Set(overlay.deleted);
  const reservedBytes = Math.max(0, deltaBytes);
  const reservedEntries = Math.max(0, deltaEntries);
  const releasedBytes = Math.min(0, deltaBytes);
  const releasedEntries = Math.min(0, deltaEntries);
  const nextFiles = new Map<string, { path: string; data: Uint8Array }>();
  const nextDeleted = new Set(deleted);
  overlay.budget?.adjust(reservedBytes, reservedEntries);
  try {
    for (const [key, file] of normalizedFiles) nextFiles.set(key, storedFile(file.path, file.data.slice()));
  } catch (error) {
    overlay.budget?.adjust(-reservedBytes, -reservedEntries);
    throw error;
  }
  let settled = false;
  return {
    commit() {
      if (settled) return;
      overlay.budget?.adjust(releasedBytes, releasedEntries);
      try {
        overlay.files.clear();
        overlay.deleted.clear();
        for (const [key, file] of nextFiles) overlay.files.set(key, file);
        for (const key of nextDeleted) overlay.deleted.add(key);
      } catch (error) {
        overlay.files.clear();
        overlay.deleted.clear();
        for (const [key, file] of previousFiles) overlay.files.set(key, file);
        for (const key of previousDeleted) overlay.deleted.add(key);
        overlay.budget?.adjust(-releasedBytes, -releasedEntries);
        throw error;
      }
      settled = true;
      notifyMemoryOverlayListeners(overlay, [...changedPaths.values()]);
    },
    rollback() {
      if (settled) return;
      settled = true;
      overlay.budget?.adjust(-reservedBytes, -reservedEntries);
    },
  };
}

function notifyMemoryOverlayListeners(
  overlay: MemoryWriteOverlay,
  paths: readonly string[],
): void {
  if (!paths.length) return;
  for (const listener of [...memoryOverlayListeners(overlay)]) {
    try {
      listener(paths);
    } catch {
      // Cache invalidation must not roll back an already-applied overlay.
    }
  }
}

export function writeMemoryOverlay(
  files: Map<string, { path: string; data: Uint8Array }>,
  deleted: Set<string>,
  key: string,
  path: string,
  data: Uint8Array,
  budget?: MemoryOverlayBudget,
): void {
  const previous = files.get(key);
  const hadDeletion = deleted.has(key);
  const currentBytes = overlayBytes(files);
  const nextBytes = currentBytes - (previous?.data.byteLength ?? 0) + data.byteLength;
  const nextEntries = files.size + deleted.size - (previous ? 1 : 0) - (hadDeletion ? 1 : 0) + 1;
  assertMemoryOverlayCapacity(nextBytes, nextEntries);
  const copy = data.slice();
  const deltaBytes = nextBytes - currentBytes;
  const deltaEntries = nextEntries - files.size - deleted.size;
  let adjusted = false;
  try {
    budget?.adjust(deltaBytes, deltaEntries);
    adjusted = true;
    deleted.delete(key);
    files.set(key, storedFile(path, copy));
  } catch (error) {
    if (adjusted) budget?.adjust(-deltaBytes, -deltaEntries);
    if (previous) files.set(key, previous);
    else files.delete(key);
    if (hadDeletion) deleted.add(key);
    else deleted.delete(key);
    throw error;
  }
}

export function deleteMemoryOverlay(
  files: Map<string, { path: string; data: Uint8Array }>,
  deleted: Set<string>,
  key: string,
  budget?: MemoryOverlayBudget,
): void {
  const previous = files.get(key);
  const hadDeletion = deleted.has(key);
  if (hadDeletion) return;
  const currentBytes = overlayBytes(files);
  const nextBytes = currentBytes - (previous?.data.byteLength ?? 0);
  const nextEntries = files.size + deleted.size - (previous ? 1 : 0) + 1;
  assertMemoryOverlayCapacity(nextBytes, nextEntries);
  const deltaBytes = nextBytes - currentBytes;
  const deltaEntries = nextEntries - files.size - deleted.size;
  let adjusted = false;
  try {
    budget?.adjust(deltaBytes, deltaEntries);
    adjusted = true;
    files.delete(key);
    deleted.add(key);
  } catch (error) {
    if (adjusted) budget?.adjust(-deltaBytes, -deltaEntries);
    if (previous) files.set(key, previous);
    else files.delete(key);
    if (hadDeletion) deleted.add(key);
    else deleted.delete(key);
    throw error;
  }
}

export function removeMemoryOverlayEntry(
  files: Map<string, { path: string; data: Uint8Array }>,
  deleted: Set<string>,
  key: string,
  budget?: MemoryOverlayBudget,
): void {
  const previous = files.get(key);
  const hadDeletion = deleted.has(key);
  if (!previous && !hadDeletion) return;
  budget?.adjust(-(previous?.data.byteLength ?? 0), -1);
  files.delete(key);
  deleted.delete(key);
}

function assertMemoryOverlayCapacity(bytes: number, entries: number): void {
  if (bytes > MAX_MEMORY_OVERLAY_BYTES) {
    throw new Error(`memory-only overlay exceeds ${formatBytes(MAX_MEMORY_OVERLAY_BYTES)}`);
  }
  if (entries > MAX_MEMORY_OVERLAY_ENTRIES) {
    throw new Error(`memory-only overlay exceeds ${MAX_MEMORY_OVERLAY_ENTRIES} entries`);
  }
}

function formatBytes(bytes: number): string {
  if (bytes % (1024 * 1024 * 1024) === 0) return `${bytes / (1024 * 1024 * 1024)} GiB`;
  if (bytes % (1024 * 1024) === 0) return `${bytes / (1024 * 1024)} MiB`;
  return `${bytes} bytes`;
}
