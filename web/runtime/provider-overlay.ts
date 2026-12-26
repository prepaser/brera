import {
  READ_ONLY_CAPABILITIES,
  READ_WRITE_CAPABILITIES,
  isWriteUncertain,
  type FileProvider,
  type OverlayStateRecord,
  type ProviderCapabilities,
  type ProviderEntry,
  type ProviderProgressObserver,
  type ProviderRequestOptions,
  type ProviderScanFileReceipt,
  type ProviderWriteRead,
} from "./provider-types.js";
import {
  compareEntries,
  foldPath,
  hasOverlayAncestor,
  joinPath,
  normalizePath,
  normalizedRevisionPaths,
  overlayAncestors,
  overlayPathKey,
  parentPath,
  pathParts,
} from "./provider-paths.js";
import { LocalFileProvider } from "./provider-local.js";
import { ScopedFileProvider } from "./provider-scoped.js";
import { selectOverlayIdentityEntry } from "./provider-path-resolution.js";
import { digestBytes } from "./provider-digest.js";
import { abortableHostWait, schedulerYield } from "./runtime-helpers.js";
import { mapProviderTasks } from "./provider-revision.js";
import {
  OverlayStateBusyError,
  OverlayListingCache as ListingCache,
  type OverlayStateReader,
  knownResourceSize,
  committedPreviousOverlayState,
  loadOverlayStatePaths,
  loadOverlayStateBranch,
  loadOverlayStates,
  readProviderFileWithReceipt,
  overlayReservationExpired,
  overlayStateKey,
  overlayStateReader,
  overlayListingCache,
  overlayStateScope,
  releaseOverlayStateReservation,
  saveOverlayState,
  reserveOverlayState,
  withOverlayMutationLock,
} from "./provider-internals.js";

const OVERLAY_RECOVERY_TIMEOUT_MS = 500;
const OVERLAY_INITIALIZATION_TIMEOUT_MS = 30_000;
const MAX_DIRECT_ANCESTOR_LOOKUPS = 64;

export class OverlayFileProvider implements FileProvider {
  readonly kind = "overlay";
  readonly identity: string;
  readonly #base: FileProvider;
  readonly #overlay: FileProvider;
  readonly #baseFirst: boolean;
  readonly #written = new Map<string, string>();
  readonly #deleted = new Map<string, string>();
  readonly #overlayId: string;
  #stateReady: Promise<void> | null = null;
  #stateAttempt: { readonly promise: Promise<void>; readonly controller: AbortController; waiters: number } | null = null;
  #stateScope = "";
  #stateTail: Promise<void> = Promise.resolve();
  readonly #stateReservations = new Map<string, string>();
  readonly #uncertainReservations = new Set<string>();
  readonly writeFileIfUnchanged?: (
    path: string,
    data: Uint8Array,
    expected: Uint8Array,
    signal?: AbortSignal,
    receipt?: object,
  ) => Promise<boolean>;
  readonly readFileForWriteWithReceipt?: (path: string, signal?: AbortSignal) => Promise<ProviderWriteRead>;
  readonly writeFileIfMissing?: (path: string, data: Uint8Array, signal?: AbortSignal) => Promise<boolean>;
  readonly deleteFileIfUnchanged?: (path: string, expected: Uint8Array, signal?: AbortSignal) => Promise<boolean>;

  constructor(base: FileProvider, overlay: FileProvider, overlayId: string, baseFirst = false) {
    this.#base = base;
    this.#overlay = overlay;
    this.#overlayId = overlayId;
    this.#baseFirst = baseFirst;
    this.identity = `${base.identity}+extension:${overlayId}@${overlay.identity}`;
    if (base.readFileForWriteWithReceipt) {
      this.readFileForWriteWithReceipt = async (path, signal) => {
        await this.ready(signal);
        return base.readFileForWriteWithReceipt!(path, signal);
      };
    }
    if (base.writeFileIfUnchanged) {
      this.writeFileIfUnchanged = async (path, data, expected, signal, receipt) => {
        signal?.throwIfAborted();
        await this.ready(signal);
        return this.withMutation(async () => {
          signal?.throwIfAborted();
          const reservation = await this.ensureStateCapacity(path, "written", expected, data, signal);
          try {
            const written = await base.writeFileIfUnchanged!(path, data, expected, signal, receipt);
            if (written) {
              try {
                await this.markWritten(path);
              } catch (error) {
                await this.rollbackWritten(path, expected, data, error);
              }
            }
            else await this.releaseStateReservation(path, reservation);
            return written;
          } catch (error) {
            await this.reconcileFailedTransition(path, reservation, error, signal);
            throw error;
          }
        }, signal);
      };
    }
    if (base.deleteFileIfUnchanged) {
      this.deleteFileIfUnchanged = async (path, expected, signal) => {
        signal?.throwIfAborted();
        await this.ready(signal);
        return this.withMutation(async () => {
          signal?.throwIfAborted();
          const reservation = await this.ensureStateCapacity(path, "deleted", expected, null, signal);
          try {
            const deleted = await base.deleteFileIfUnchanged!(path, expected, signal);
            if (deleted) {
              try {
                await this.markDeleted(path);
              } catch (error) {
                await this.rollbackDeleted(path, expected, error);
              }
            } else {
              await this.releaseStateReservation(path, reservation);
            }
            return deleted;
          } catch (error) {
            await this.reconcileFailedTransition(path, reservation, error, signal);
            throw error;
          }
        }, signal);
      };
    }
    if (base.writeFileIfMissing) {
      this.writeFileIfMissing = async (path, data, signal) => {
        signal?.throwIfAborted();
        await this.ready(signal);
        return this.withMutation(async () => {
          signal?.throwIfAborted();
          await this.refreshStates([path], signal);
          const key = overlayPathKey(path);
          if (this.#written.has(key) || this.#deleted.has(key)) {
            const existing = await this.resolveBaseFile(path, signal);
            if (existing) {
              await this.markWritten(existing.path);
              return false;
            }
          }
          const reservation = await this.ensureStateCapacity(path, "written", null, data, signal);
          try {
            const written = await base.writeFileIfMissing!(path, data, signal);
            if (written) {
              try {
                await this.markWritten(path);
              } catch (error) {
                await this.rollbackWritten(path, null, data, error);
              }
            }
            else await this.releaseStateReservation(path, reservation);
            return written;
          } catch (error) {
            await this.reconcileFailedTransition(path, reservation, error, signal);
            throw error;
          }
        }, signal);
      };
    }
  }

  get writable(): boolean {
    return this.#base.writable;
  }

  private ready(signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    if (!this.#stateReady) {
      const controller = new AbortController();
      const pending = this.initializeState(controller.signal);
      const attempt = { promise: pending, controller, waiters: 0 };
      this.#stateReady = pending;
      this.#stateAttempt = attempt;
      void pending.then(() => {
        if (this.#stateAttempt === attempt) this.#stateAttempt = null;
      }, () => {
        if (this.#stateReady === pending) this.#stateReady = null;
        if (this.#stateAttempt === attempt) this.#stateAttempt = null;
      });
    }
    const pending = this.#stateReady;
    const attempt = this.#stateAttempt;
    if (attempt) attempt.waiters += 1;
    return abortableHostWait(pending, signal).finally(() => {
      if (!attempt) return;
      attempt.waiters -= 1;
      if (attempt.waiters === 0 && signal?.aborted && this.#stateAttempt === attempt) {
        this.#stateReady = null;
        this.#stateAttempt = null;
        attempt.controller.abort(signal.reason);
      }
    });
  }

  private async initializeState(signal: AbortSignal): Promise<void> {
    const controller = new AbortController();
    const abort = (): void => controller.abort(signal.reason);
    if (signal.aborted) abort();
    else signal.addEventListener("abort", abort, { once: true });
    const timer = setTimeout(() => controller.abort(new DOMException("overlay initialization timed out", "TimeoutError")), OVERLAY_INITIALIZATION_TIMEOUT_MS);
    try {
      const scope = await abortableHostWait(overlayStateScope(
        this.#base.physicalWriteIdentity ?? this.#base.identity,
        this.#overlayId,
        this.#overlay.physicalWriteIdentity ?? this.#overlay.identity,
      ), controller.signal);
      controller.signal.throwIfAborted();
      this.#stateScope = scope;
      const states = await abortableHostWait(loadOverlayStates(scope), controller.signal);
      const recovered: OverlayStateRecord[] = [];
      for (const state of states) {
        const current = state.state === "reserved"
          ? await abortableHostWait(this.recoverState(state, true, controller.signal), controller.signal)
          : state;
        controller.signal.throwIfAborted();
        if (current) recovered.push(current);
      }
      for (const state of recovered) this.applyState(state);
    } finally {
      clearTimeout(timer);
      signal.removeEventListener("abort", abort);
    }
  }

  get physicalWriteIdentity(): string {
    return this.#base.physicalWriteIdentity ?? this.#base.identity;
  }

  get capabilities(): ProviderCapabilities {
    return this.#base.capabilities.write ? READ_WRITE_CAPABILITIES : READ_ONLY_CAPABILITIES;
  }

  async list(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ): Promise<ProviderEntry[]> {
    return this.listWithCache(path, signal, onProgress, new ListingCache());
  }

  private async listWithCache(
    path: string,
    signal: AbortSignal | undefined,
    onProgress: ProviderProgressObserver | undefined,
    cache: ListingCache,
  ): Promise<ProviderEntry[]> {
    signal?.throwIfAborted();
    await this.ready(signal);
    signal?.throwIfAborted();
    return this.withMutation(async () => {
      signal?.throwIfAborted();
      if (this.#baseFirst) return this.listBaseFirst(path, signal, onProgress, cache);
      if (path && await this.hasOverlayFileAncestor(path, signal, cache)) return [];
      const overlayEntry = path ? await this.overlayEntry(path, signal, cache) : undefined;
      if (overlayEntry && !overlayEntry.directory) return [];
      let base: ProviderEntry[];
      let overlay: ProviderEntry[];
      const baseEntry = path ? await this.baseEntry(path, signal, cache) : undefined;
      if (overlayEntry?.directory) {
        base = baseEntry?.directory
          ? await this.listBaseDirectory(baseEntry.path, signal, onProgress, cache)
          : [];
        overlay = await this.listProvider(this.#overlay, overlayEntry.path, signal, onProgress, cache);
      } else {
        [base, overlay] = await Promise.all([
          baseEntry?.directory
            ? this.listBaseDirectory(baseEntry.path, signal, onProgress, cache)
            : this.listBaseDirectory(path, signal, onProgress, cache),
          this.listProvider(this.#overlay, path, signal, onProgress, cache),
        ]);
      }
      signal?.throwIfAborted();
      await this.refreshPathStates(path, [
        ...base.filter((entry) => !(entry.literalBackslash || entry.invalidUtf8)).map((entry) => entry.path),
        ...overlay.filter((entry) => !(entry.literalBackslash || entry.invalidUtf8)).map((entry) => entry.path),
      ], signal);
      await this.reconcileList(path, base.filter((entry) => !(entry.literalBackslash || entry.invalidUtf8)), signal);
      if (await this.hasOverlayFileAtOrAbove(path, signal, cache)) return [];
      if (this.isShadowedDirectory(path)) return [];
      const baseByKey = new Map(base.filter((entry) => !(entry.literalBackslash || entry.invalidUtf8)).map((entry) => [overlayPathKey(entry.path), entry]));
      const baseByPath = new Map<string, ProviderEntry>();
      for (const entry of base) if (!entry.literalBackslash && !entry.invalidUtf8 && !baseByPath.has(entry.path)) baseByPath.set(entry.path, entry);
      return mergeOverlayEntries(base, overlay)
        .filter((entry) => entry.literalBackslash || entry.invalidUtf8 || !this.isHidden(entry.path))
        .map((entry) => {
          if (entry.literalBackslash || entry.invalidUtf8) return entry;
          const key = overlayPathKey(entry.path);
          if (!this.#written.has(key)) return entry;
          const statePath = this.#written.get(key);
          return (statePath ? baseByPath.get(statePath) : undefined) ??
            baseByKey.get(key) ?? entry;
        });
    }, signal);
  }

  async listForWrite(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ): Promise<ProviderEntry[]> {
    await this.ready(signal);
    signal?.throwIfAborted();
    return this.#base.listForWrite
      ? this.#base.listForWrite(path, signal, onProgress)
      : this.#base.list(path, signal, onProgress);
  }

  async readFile(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ): Promise<Uint8Array | null> {
    return this.readFileWithCache(path, signal, onProgress, new ListingCache());
  }

  async captureFileRevision(
    paths: readonly string[],
    options: ProviderRequestOptions = {},
  ): Promise<readonly ProviderScanFileReceipt[]> {
    const { signal: ownerSignal, onProgress } = options;
    const reader = (options as ProviderRequestOptions & { [overlayStateReader]?: OverlayStateReader })[overlayStateReader];
    const cache = (options as ProviderRequestOptions & { [overlayListingCache]?: ListingCache })[overlayListingCache] ?? new ListingCache();
    ownerSignal?.throwIfAborted();
    await this.ready(ownerSignal);
    return mapProviderTasks(normalizedRevisionPaths(paths), 8, ownerSignal, async (path, signal) => {
      const progress = (delta: number): void => {
        if (!signal?.aborted) onProgress?.(delta);
      };
      const receipt = await withOverlayMutationLock(this.#stateScope, async () => {
        const normalized = normalizePath(path);
        const ancestors = overlayAncestors(normalized);
        const states = await abortableHostWait(
          ancestors.length > MAX_DIRECT_ANCESTOR_LOOKUPS
            ? loadOverlayStateBranch(this.#stateScope, normalized, [], reader)
            : loadOverlayStatePaths(this.#stateScope, [normalized, ...ancestors], reader),
          signal,
        );
        if (states.some((state) => state.state === "reserved")) return null;
        for (const state of states) this.applyState(state);
        const key = overlayPathKey(normalized);
        if (hasOverlayAncestor(key, this.#deleted, this.#written)) {
          return { path, digest: "missing" };
        }
        const written = this.#written.get(key);
        if (written) {
          const data = await abortableHostWait(this.#base.readFile(written, signal, progress), signal);
          if (!data) return null;
          return { path, digest: await digestBytes(data), bytes: data.byteLength };
        }
        if (this.#deleted.has(key)) return null;
        let provider: FileProvider;
        let physicalPath: string;
        if (this.#baseFirst) {
          if (await this.hasPreferredFile(normalized, false, signal, cache)) {
            return { path, digest: "missing" };
          }
          const entry = await this.baseEntry(normalized, signal, cache);
          if (entry?.directory) return { path, digest: "missing" };
          const fallback = entry ? undefined : await this.resolveOverlayEntry(normalized, signal, cache);
          if (!entry && (!fallback || fallback.directory)) return { path, digest: "missing" };
          provider = entry ? this.#base : this.#overlay;
          physicalPath = (entry ?? fallback)!.path;
        } else {
          if (await this.hasOverlayFileAncestor(normalized, signal, cache)) {
            return { path, digest: "missing" };
          }
          const entry = await this.overlayEntry(normalized, signal, cache);
          if (entry?.directory) return { path, digest: "missing" };
          provider = entry ? this.#overlay : this.#base;
          physicalPath = entry?.path ?? normalized;
        }
        if (provider.captureFileRevision) {
          const revisionOptions = {
            ...options,
            [overlayListingCache]: cache,
            ...(signal ? { signal } : {}),
            onProgress: progress,
          };
          const values = await abortableHostWait(provider.captureFileRevision([physicalPath], revisionOptions), signal);
          if (values.length !== 1 || values[0]?.path !== physicalPath) {
            throw new Error(`resource revision returned an invalid receipt for ${physicalPath}`);
          }
          const digest = values[0].digest;
          const bytes = values[0].bytes ?? knownResourceSize(provider, physicalPath, digest);
          return { path, digest, ...(bytes === undefined ? {} : { bytes }) };
        }
        const read = await readProviderFileWithReceipt(provider, physicalPath, {
          ...options,
          ...(signal ? { signal } : {}),
          onProgress: progress,
        }, signal);
        const bytes = read.data?.byteLength ?? knownResourceSize(provider, physicalPath, read.digest)
          ?? knownResourceSize(this, path, read.digest);
        return { path, digest: read.digest, ...(bytes === undefined ? {} : { bytes }) };
      }, signal, "shared");
      if (receipt) return receipt;
      let observed = 0;
      const bytes = await this.readFileWithCache(path, signal, (delta) => {
        if (delta > 0) observed += delta;
        progress(delta);
      }, new ListingCache());
      if (bytes && bytes.byteLength > observed) progress(bytes.byteLength - observed);
      return { path, digest: bytes ? await digestBytes(bytes) : "missing", ...(bytes ? { bytes: bytes.byteLength } : {}) };
    });
  }

  async fileExists(path: string, signal?: AbortSignal): Promise<boolean> {
    signal?.throwIfAborted();
    await this.ready(signal);
    return this.withMutation(async () => {
      await this.refreshPathStates(path, [], signal);
      const key = overlayPathKey(path);
      if (hasOverlayAncestor(key, this.#deleted, this.#written)) return false;
      const statePath = this.#written.get(key) ?? this.#deleted.get(key);
      if (statePath) {
        const entry = await this.resolveBaseEntry(path, signal);
        const exists = !!entry && !entry.directory && await this.providerFileExists(this.#base, entry.path, signal);
        if (exists && this.#deleted.has(key)) await this.markWritten(entry!.path);
        if (!exists && this.#written.has(key)) await this.markDeleted(statePath);
        return exists;
      }
      if (this.isHidden(path)) return false;
      const cache = new ListingCache();
      if (this.#baseFirst) {
        if (await this.hasPreferredFile(path, false, signal, cache)) return false;
        const entry = await this.baseEntry(path, signal, cache);
        if (entry) return !entry.directory && await this.providerFileExists(this.#base, entry.path, signal);
        const fallback = await this.resolveOverlayEntry(path, signal, cache);
        return !!fallback && !fallback.directory && await this.providerFileExists(this.#overlay, fallback.path, signal);
      }
      if (await this.hasOverlayFileAncestor(path, signal, cache)) return false;
      const entry = await this.overlayEntry(path, signal, cache);
      if (entry) return !entry.directory && await this.providerFileExists(this.#overlay, entry.path, signal);
      return this.providerFileExists(this.#base, path, signal);
    }, signal);
  }

  private async providerFileExists(provider: FileProvider, path: string, signal?: AbortSignal): Promise<boolean> {
    if (provider.fileExists) return abortableHostWait(provider.fileExists(path, signal), signal);
    const entries = await abortableHostWait(provider.list(parentPath(path), signal), signal);
    signal?.throwIfAborted();
    return entries.some((entry) => entry.path === path && !entry.directory);
  }

  private async readFileWithCache(
    path: string,
    signal: AbortSignal | undefined,
    onProgress: ProviderProgressObserver | undefined,
    cache: ListingCache,
  ): Promise<Uint8Array | null> {
    signal?.throwIfAborted();
    await this.ready(signal);
    signal?.throwIfAborted();
    return this.withMutation(async () => {
      signal?.throwIfAborted();
      await this.refreshPathStates(path, [], signal);
      const key = overlayPathKey(path);
      if (hasOverlayAncestor(key, this.#deleted, this.#written)) return null;
      const statePath = this.#written.get(key) ?? this.#deleted.get(key);
      if (statePath) {
        const data = await abortableHostWait(
          this.#base.readFile(statePath, signal, onProgress),
          signal,
        );
        if (data) {
          if (this.#deleted.has(key)) await this.markWritten(statePath);
          return data;
        }
        const resolved = await this.resolveBaseFile(path, signal);
        if (resolved) {
          await this.markWritten(resolved.path);
          return resolved.data;
        }
        if (this.#written.has(key)) await this.markDeleted(statePath);
        return null;
      }
      if (this.isHidden(path)) return null;
      if (this.#baseFirst) {
        if (await this.hasPreferredFile(path, false, signal, cache)) return null;
        const entry = await this.baseEntry(path, signal, cache);
        if (entry) {
          if (entry.directory) return null;
          const read = this.#base instanceof OverlayFileProvider
            ? this.#base.readFileWithCache(entry.path, signal, onProgress, cache)
            : this.#base.readFile(entry.path, signal, onProgress);
          return abortableHostWait(read, signal);
        }
        const fallback = await this.resolveOverlayEntry(path, signal, cache);
        return !fallback || fallback.directory
          ? null
          : abortableHostWait(this.#overlay.readFile(fallback.path, signal, onProgress), signal);
      }
      if (await this.hasOverlayFileAncestor(path, signal, cache)) return null;
      const entry = await this.overlayEntry(path, signal, cache);
      if (entry) {
        return entry.directory
          ? null
          : await abortableHostWait(this.#overlay.readFile(entry.path, signal, onProgress), signal);
      }
      const read = this.#base instanceof OverlayFileProvider
        ? this.#base.readFileWithCache(path, signal, onProgress, cache)
        : this.#base.readFile(path, signal, onProgress);
      return abortableHostWait(read, signal);
    }, signal);
  }

  async readFileForWrite(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    await this.ready(signal);
    signal?.throwIfAborted();
    return this.#base.readFileForWrite?.(path, signal) ?? this.#base.readFile(path, signal);
  }

  async writeFile(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    await this.ready(signal);
    await this.withMutation(async () => {
      signal?.throwIfAborted();
      const original = await this.readBaseForWrite(path, signal);
      const reservation = await this.ensureStateCapacity(path, "written", original, data, signal);
      try {
        await this.#base.writeFile(path, data, signal);
        try {
          await this.markWritten(path);
        } catch (error) {
          await this.rollbackWritten(path, original, data, error);
        }
      } catch (error) {
        await this.reconcileFailedTransition(path, reservation, error, signal);
        throw error;
      }
    }, signal);
  }

  async writeFileAtomic(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    await this.ready(signal);
    await this.withMutation(async () => {
      signal?.throwIfAborted();
      const original = await this.readBaseForWrite(path, signal);
      const reservation = await this.ensureStateCapacity(path, "written", original, data, signal);
      try {
        await (this.#base.writeFileAtomic?.(path, data, signal) ?? this.#base.writeFile(path, data, signal));
        try {
          await this.markWritten(path);
        } catch (error) {
          await this.rollbackWritten(path, original, data, error);
        }
      } catch (error) {
        await this.reconcileFailedTransition(path, reservation, error, signal);
        throw error;
      }
    }, signal);
  }

  async restoreFileIfOwned(
    path: string,
    data: Uint8Array,
    written: Uint8Array,
    signal?: AbortSignal,
  ): Promise<boolean> {
    signal?.throwIfAborted();
    await this.ready(signal);
    return this.withMutation(async () => {
      signal?.throwIfAborted();
      const reservation = await this.ensureStateCapacity(path, "written", written, data, signal);
      try {
        const restored = await (this.#base.restoreFileIfOwned?.(path, data, written, signal) ?? Promise.resolve(false));
        if (restored) {
          try {
            await this.markWritten(path);
          } catch (error) {
            await this.rollbackWritten(path, written, data, error);
          }
        } else await this.releaseStateReservation(path, reservation);
        return restored;
      } catch (error) {
        await this.reconcileFailedTransition(path, reservation, error, signal);
        throw error;
      }
    }, signal);
  }

  releaseFileWriteOwnership(path: string, written: Uint8Array): void {
    this.#base.releaseFileWriteOwnership?.(path, written);
  }

  async deleteFile(path: string, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    await this.ready(signal);
    await this.withMutation(async () => {
      signal?.throwIfAborted();
      const original = await this.readBaseForWrite(path, signal);
      const reservation = await this.ensureStateCapacity(path, "deleted", original, null, signal);
      try {
        await this.#base.deleteFile(path, signal);
        try {
          await this.markDeleted(path);
        } catch (error) {
          await this.rollbackDeleted(path, original, error);
        }
      } catch (error) {
        await this.reconcileFailedTransition(path, reservation, error, signal);
        throw error;
      }
    }, signal);
  }

  invalidate(): void {
    this.#base.invalidate?.();
    this.#overlay.invalidate?.();
  }

  private async markWritten(path: string): Promise<void> {
    await this.ensureStateCapacity(path);
    const key = overlayPathKey(path);
    const previousWritten = this.#written.get(key);
    const previousDeleted = this.#deleted.get(key);
    this.#written.set(key, path);
    this.#deleted.delete(key);
    try {
      await this.saveState(path, "written");
    } catch (error) {
      if (previousWritten === undefined) this.#written.delete(key);
      else this.#written.set(key, previousWritten);
      if (previousDeleted === undefined) this.#deleted.delete(key);
      else this.#deleted.set(key, previousDeleted);
      throw error;
    }
  }

  private async markDeleted(path: string): Promise<void> {
    await this.ensureStateCapacity(path);
    const key = overlayPathKey(path);
    const previousWritten = this.#written.get(key);
    const previousDeleted = this.#deleted.get(key);
    this.#written.delete(key);
    this.#deleted.set(key, path);
    try {
      await this.saveState(path, "deleted");
    } catch (error) {
      if (previousWritten === undefined) this.#written.delete(key);
      else this.#written.set(key, previousWritten);
      if (previousDeleted === undefined) this.#deleted.delete(key);
      else this.#deleted.set(key, previousDeleted);
      throw error;
    }
  }

  private async saveState(path: string, state: OverlayStateRecord["state"]): Promise<void> {
    const key = overlayStateKey(this.#stateScope, path);
    const reservation = this.#stateReservations.get(key);
    const record = {
      key,
      scope: this.#stateScope,
      pathKey: overlayPathKey(path),
      path,
      state,
      updatedAt: Date.now(),
    } satisfies OverlayStateRecord;
    const pending = this.#stateTail.then(() => saveOverlayState(record, reservation));
    this.#stateTail = pending.catch(() => undefined);
    await pending;
    if (reservation && this.#stateReservations.get(key) === reservation) {
      this.#stateReservations.delete(key);
    }
  }

  private async ensureStateCapacity(
    path: string,
    transitionState?: "written" | "deleted",
    before?: Uint8Array | null,
    after?: Uint8Array | null,
    signal?: AbortSignal,
  ): Promise<string | null> {
    const key = overlayStateKey(this.#stateScope, path);
    const own = this.#stateReservations.get(key);
    if (own && transitionState) await this.reconcileOwnedTransition(path, own, signal);
    const current = this.#stateReservations.get(key);
    if (current) return current;
    const reservation = crypto.randomUUID();
    const transition = transitionState
      ? {
          transitionState,
          beforeDigest: before ? await digestBytes(before) : null,
          afterDigest: after ? await digestBytes(after) : null,
        }
      : undefined;
    const result = await reserveOverlayState(this.#stateScope, path, reservation, transition);
    if (result === "busy") throw new Error("overlay state transition is in progress; retry the write");
    if (result === "reserved") this.#stateReservations.set(key, reservation);
    return result === "reserved" ? reservation : null;
  }

  private async reconcileOwnedTransition(
    path: string,
    reservation: string,
    signal?: AbortSignal,
  ): Promise<void> {
    signal?.throwIfAborted();
    const states = await abortableHostWait(
      loadOverlayStatePaths(this.#stateScope, [path]),
      signal,
    );
    const state = states.find((entry) => entry.state === "reserved" && entry.reservation === reservation);
    if (!state) {
      this.clearStateReservation(path, reservation);
      return;
    }
    this.assertReservationSettled(state, reservation);
    const recovered = await this.recoverState(state, false, signal, reservation);
    if (recovered) this.applyState(recovered);
    this.clearStateReservation(path, reservation);
  }

  private async recoverState(
    state: OverlayStateRecord,
    allowBusy = false,
    signal?: AbortSignal,
    ownerReservation?: string,
  ): Promise<OverlayStateRecord | null> {
    signal?.throwIfAborted();
    if (state.state !== "reserved") return state;
    if (!state.reservation) throw new Error(`invalid overlay state transition for ${state.path}`);
    if (!overlayReservationExpired(state) && state.reservation !== ownerReservation) {
      if (allowBusy) return null;
      throw new OverlayStateBusyError(state.path);
    }
    if (!state.transitionState || state.beforeDigest === undefined || state.afterDigest === undefined) {
      if (!state.previousState || !state.previousPath) {
        throw new Error(`overlay state transition for ${state.path} requires recovery`);
      }
      await releaseOverlayStateReservation(this.#stateScope, state.path, state.reservation, false);
      signal?.throwIfAborted();
      return committedPreviousOverlayState(state);
    }
    const current = await abortableHostWait(this.readBaseForWrite(state.path, signal), signal);
    signal?.throwIfAborted();
    const digest = current ? await abortableHostWait(digestBytes(current), signal) : null;
    signal?.throwIfAborted();
    if (digest === state.beforeDigest && state.beforeDigest === state.afterDigest) {
      await releaseOverlayStateReservation(this.#stateScope, state.path, state.reservation, false);
      signal?.throwIfAborted();
      if (state.previousState && state.previousPath) return committedPreviousOverlayState(state);
      return null;
    }
    if (digest === state.afterDigest) {
      const recovered = {
        key: state.key,
        scope: state.scope,
        pathKey: overlayPathKey(state.path),
        path: state.path,
        state: state.transitionState,
        updatedAt: Date.now(),
      } satisfies OverlayStateRecord;
      try {
        await saveOverlayState(recovered, state.reservation);
        signal?.throwIfAborted();
        return recovered;
      } catch (error) {
        if (!(error instanceof Error) || !error.message.includes("superseded")) throw error;
        signal?.throwIfAborted();
        const latest = (await loadOverlayStatePaths(this.#stateScope, [state.path]))[0];
        signal?.throwIfAborted();
        if (latest && latest.state !== "reserved") return latest;
        if (allowBusy) return null;
        throw new OverlayStateBusyError(state.path);
      }
    }
    if (digest === state.beforeDigest) {
      await releaseOverlayStateReservation(this.#stateScope, state.path, state.reservation, false);
      signal?.throwIfAborted();
      if (state.previousState && state.previousPath) return committedPreviousOverlayState(state);
      return null;
    }
    throw new Error(`overlay state transition for ${state.path} is ambiguous`);
  }

  private async recoverStateBounded(
    state: OverlayStateRecord,
    allowBusy: boolean,
    signal?: AbortSignal,
    ownerReservation?: string,
  ): Promise<OverlayStateRecord | null> {
    const controller = new AbortController();
    const abort = (): void => controller.abort(signal?.reason);
    if (signal?.aborted) abort();
    else signal?.addEventListener("abort", abort, { once: true });
    const timer = setTimeout(() => {
      if (!controller.signal.aborted) {
        controller.abort(new DOMException("overlay state recovery timed out", "TimeoutError"));
      }
    }, OVERLAY_RECOVERY_TIMEOUT_MS);
    try {
      return await this.recoverState(state, allowBusy, controller.signal, ownerReservation);
    } finally {
      clearTimeout(timer);
      signal?.removeEventListener("abort", abort);
    }
  }

  private async releaseStateReservation(path: string, reservation: string | null): Promise<void> {
    if (!reservation) return;
    await releaseOverlayStateReservation(this.#stateScope, path, reservation, false);
    this.clearStateReservation(path, reservation);
  }

  private clearStateReservation(path: string, reservation: string): void {
    this.#uncertainReservations.delete(reservation);
    const key = overlayStateKey(this.#stateScope, path);
    if (this.#stateReservations.get(key) === reservation) {
      this.#stateReservations.delete(key);
    }
  }

  private async reconcileFailedTransition(
    path: string,
    reservation: string | null,
    error: unknown,
    signal?: AbortSignal,
  ): Promise<void> {
    if (!reservation) return;
    try {
      const state = (await loadOverlayStatePaths(this.#stateScope, [path]))
        .find((entry) => entry.state === "reserved" && entry.reservation === reservation);
      if (!state) {
        this.clearStateReservation(path, reservation);
        return;
      }
      if (state.beforeDigest !== state.afterDigest &&
        (isWriteUncertain(error) || error instanceof AggregateError || signal?.aborted ||
          error instanceof DOMException && (error.name === "AbortError" || error.name === "TimeoutError"))) {
        this.#uncertainReservations.add(reservation);
        return;
      }
      const recovered = await this.recoverStateBounded(state, false, undefined, reservation);
      if (recovered) this.applyState(recovered);
      this.clearStateReservation(path, reservation);
    } catch {
      // Keep the durable reservation for a later recovery after an ambiguous write.
    }
  }

  private assertReservationSettled(state: OverlayStateRecord, reservation?: string): void {
    if (!reservation || !this.#uncertainReservations.has(reservation)) return;
    if (state.state !== "reserved" || state.reservation !== reservation) {
      this.#uncertainReservations.delete(reservation);
      return;
    }
    if (!overlayReservationExpired(state)) throw new OverlayStateBusyError(state.path);
    this.#uncertainReservations.delete(reservation);
  }

  private async rollbackWritten(
    path: string,
    original: Uint8Array | null,
    written: Uint8Array,
    stateError: unknown,
  ): Promise<never> {
    try {
      if (original && this.#base.writeFileIfUnchanged) {
        if (await this.#base.writeFileIfUnchanged(path, original, written)) {
          this.#base.releaseFileWriteOwnership?.(path, original);
          throw stateError;
        }
      } else if (original && this.#base.restoreFileIfOwned) {
        if (await this.#base.restoreFileIfOwned(path, original, written)) throw stateError;
      } else if (!original && this.#base.deleteFileIfUnchanged) {
        if (await this.#base.deleteFileIfUnchanged(path, written)) throw stateError;
      }
    } catch (rollbackError) {
      if (rollbackError === stateError) throw stateError;
      throw new AggregateError(
        [stateError, rollbackError],
        `failed to persist overlay state and restore ${path}`,
      );
    }
    throw new AggregateError(
      [stateError],
      `overlay state was not persisted after writing ${path}; the base file may require recovery`,
    );
  }

  private readBaseForWrite(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    return this.#base.readFileForWrite?.(path, signal) ?? this.#base.readFile(path, signal);
  }

  private async rollbackDeleted(
    path: string,
    original: Uint8Array | null,
    stateError: unknown,
  ): Promise<never> {
    try {
      if (original && this.#base.writeFileIfMissing) {
        if (await this.#base.writeFileIfMissing(path, original)) throw stateError;
      }
    } catch (rollbackError) {
      if (rollbackError === stateError) throw stateError;
      throw new AggregateError(
        [stateError, rollbackError],
        `failed to persist overlay state and restore ${path}`,
      );
    }
    throw new AggregateError(
      [stateError],
      `overlay state was not persisted after deleting ${path}; the base file may require recovery`,
    );
  }

  private withMutation<T>(operation: () => Promise<T>, signal?: AbortSignal): Promise<T> {
    return withOverlayMutationLock(this.#stateScope, operation, signal);
  }

  private async resolveBaseFile(
    path: string,
    signal?: AbortSignal,
  ): Promise<{ readonly path: string; readonly data: Uint8Array } | null> {
    const entry = await this.resolveBaseEntry(path, signal);
    if (!entry || entry.directory) return null;
    const data = await abortableHostWait(this.#base.readFile(entry.path, signal), signal);
    return data ? { path: entry.path, data } : null;
  }

  private async resolveBaseEntry(
    path: string,
    signal?: AbortSignal,
    cache?: ListingCache,
  ): Promise<ProviderEntry | null> {
    const parts = pathParts(path);
    let directory = "";
    let entry: ProviderEntry | undefined;
    for (let index = 0; index < parts.length; index += 1) {
      signal?.throwIfAborted();
      const requested = joinPath(directory, parts[index]!);
      const entries = await this.listProvider(this.#base, directory, signal, undefined, cache);
      entry = this.selectEntry(entries, parts[index]!, requested, cache) ?? undefined;
      if (!entry || (index < parts.length - 1 && !entry.directory)) return null;
      directory = entry.path;
    }
    return entry ?? null;
  }

  private async baseEntry(path: string, signal?: AbortSignal, cache?: ListingCache): Promise<ProviderEntry | undefined> {
    const normalized = normalizePath(path);
    try {
      return await this.resolveBaseEntry(normalized, signal, cache) ?? undefined;
    } catch (error) {
      if (error instanceof Error && error.name === "TypeMismatchError") return undefined;
      throw error;
    }
  }

  private async overlayEntry(path: string, signal?: AbortSignal, cache?: ListingCache): Promise<ProviderEntry | undefined> {
    const normalized = normalizePath(path);
    try {
      const entries = await this.listProvider(this.#overlay, parentPath(normalized), signal, undefined, cache);
      return this.selectEntry(
        entries,
        normalized.slice(normalized.lastIndexOf("/") + 1),
        normalized,
        cache,
      ) ?? undefined;
    } catch (error) {
      if (error instanceof Error && error.name === "TypeMismatchError") return undefined;
      throw error;
    }
  }

  private applyState(state: OverlayStateRecord): void {
    const key = overlayPathKey(state.path);
    if (state.state === "written") {
      this.#written.set(key, state.path);
      this.#deleted.delete(key);
    } else {
      this.#written.delete(key);
      this.#deleted.set(key, state.path);
    }
  }

  private async refreshStates(paths: readonly string[], signal?: AbortSignal): Promise<void> {
    const unique = new Map<string, string>();
    for (const path of paths) {
      const key = overlayPathKey(path, true);
      if (key) unique.set(key, path);
    }
    const states = await abortableHostWait(
      loadOverlayStatePaths(this.#stateScope, [...unique.values()]),
      signal,
    );
    await this.applyRefreshedStates(states, signal);
  }

  private async refreshPathStates(path: string, additionalPaths: readonly string[], signal?: AbortSignal): Promise<void> {
    const normalized = normalizePath(path, true);
    let depth = 0;
    for (let index = normalized.indexOf("/"); index >= 0; index = normalized.indexOf("/", index + 1)) {
      if (++depth > MAX_DIRECT_ANCESTOR_LOOKUPS) {
        const states = await abortableHostWait(loadOverlayStateBranch(this.#stateScope, normalized, additionalPaths), signal);
        await this.applyRefreshedStates(states, signal);
        return;
      }
    }
    await this.refreshStates([normalized, ...overlayAncestors(normalized), ...additionalPaths], signal);
  }

  private async applyRefreshedStates(states: readonly OverlayStateRecord[], signal?: AbortSignal): Promise<void> {
    for (const state of states) {
      signal?.throwIfAborted();
      const ownerReservation = this.#stateReservations.get(
        overlayStateKey(this.#stateScope, state.path),
      );
      this.assertReservationSettled(state, ownerReservation);
      const recovered = await this.recoverState(state, false, signal, ownerReservation);
      if (recovered) this.applyState(recovered);
      if (ownerReservation && state.reservation === ownerReservation) {
        this.clearStateReservation(state.path, ownerReservation);
      }
    }
  }

  private async reconcileList(
    path: string,
    entries: readonly ProviderEntry[],
    signal?: AbortSignal,
  ): Promise<void> {
    const requested = overlayPathKey(path, true);
    const base = new Map(entries.map((entry) => [overlayPathKey(entry.path), entry]));
    for (const [key, statePath] of [...this.#written]) {
      signal?.throwIfAborted();
      if (parentPath(key) === requested && !base.has(key)) await this.markDeleted(statePath);
    }
    for (const [key, statePath] of [...this.#deleted]) {
      signal?.throwIfAborted();
      const entry = base.get(key);
      if (parentPath(key) === requested && entry && !entry.directory) {
        await this.markWritten(entry.path ?? statePath);
      }
    }
  }

  private isHidden(path: string): boolean {
    const key = overlayPathKey(path);
    return this.#deleted.has(key) || hasOverlayAncestor(key, this.#deleted, this.#written);
  }

  private isShadowedDirectory(path: string): boolean {
    const key = overlayPathKey(path, true);
    return this.#written.has(key) || this.#deleted.has(key) || hasOverlayAncestor(key, this.#deleted, this.#written);
  }

  private async hasOverlayFileAtOrAbove(path: string, signal?: AbortSignal, cache?: ListingCache): Promise<boolean> {
    const normalized = normalizePath(path, true);
    if (!normalized) return false;
    const entry = await this.overlayEntry(normalized, signal, cache);
    if (entry && !entry.directory) return true;
    return this.hasOverlayFileAncestor(normalized, signal, cache);
  }

  private async hasOverlayFileAncestor(path: string, signal?: AbortSignal, cache?: ListingCache): Promise<boolean> {
    const normalized = normalizePath(path, true);
    if (!normalized) return false;
    if (
      this.#overlay instanceof LocalFileProvider ||
      (this.#overlay instanceof ScopedFileProvider && this.#overlay.hierarchical)
    ) {
      const parts = pathParts(normalized, true);
      parts.pop();
      let directory = "";
      for (const part of parts) {
        signal?.throwIfAborted();
        const name = foldPath(part);
        const requested = joinPath(directory, name);
        let entries: ProviderEntry[];
        try {
          entries = await this.listProvider(this.#overlay, directory, signal, undefined, cache);
        } catch (error) {
          if (error instanceof Error && error.name === "TypeMismatchError") return true;
          throw error;
        }
        const entry = this.selectEntry(entries, name, requested, cache);
        if (!entry) return false;
        if (!entry.directory) return true;
        directory = entry.path;
      }
      return false;
    }
    let end = normalized.lastIndexOf("/");
    let visited = 0;
    while (end > 0) {
      signal?.throwIfAborted();
      const entry = await this.overlayEntry(foldPath(normalized.slice(0, end)), signal, cache);
      if (entry && !entry.directory) return true;
      end = normalized.lastIndexOf("/", end - 1);
      if (++visited % 64 === 0) await abortableHostWait(schedulerYield(), signal);
    }
    return false;
  }

  private async listBaseDirectory(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
    cache?: ListingCache,
  ): Promise<ProviderEntry[]> {
    try {
      return await this.listProvider(this.#base, path, signal, onProgress, cache);
    } catch (error) {
      if (error instanceof Error && error.name === "TypeMismatchError") return [];
      throw error;
    }
  }

  private async listBaseFirst(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
    cache?: ListingCache,
  ): Promise<ProviderEntry[]> {
    if (path && await this.hasPreferredFile(path, true, signal, cache)) return [];
    const baseEntry = path ? await this.baseEntry(path, signal, cache) : undefined;
    const overlayEntry = path ? await this.resolveOverlayEntry(path, signal, cache) : undefined;
    const [baseEntries, overlayEntries] = await Promise.all([
      this.listBaseDirectory(baseEntry?.path ?? path, signal, onProgress, cache),
      !path || overlayEntry?.directory
        ? this.listProvider(this.#overlay, overlayEntry?.path ?? path, signal, onProgress, cache)
        : Promise.resolve([]),
    ]);
    signal?.throwIfAborted();
    const relativeEntries = (entries: ProviderEntry[]): ProviderEntry[] => path
      ? entries.map((entry) => {
        const name = entry.path.slice(entry.path.lastIndexOf("/") + 1);
        return { ...entry, path: entry.literalBackslash ? `${path}/${name}` : joinPath(path, name) };
      })
      : entries;
    const base = relativeEntries(baseEntries);
    const overlay = relativeEntries(overlayEntries);
    await this.refreshPathStates(path, [...base, ...overlay].filter((entry) => !(entry.literalBackslash || entry.invalidUtf8)).map((entry) => entry.path), signal);
    await this.reconcileList(path, base.filter((entry) => !(entry.literalBackslash || entry.invalidUtf8)), signal);
    if (this.isShadowedDirectory(path)) return [];
    const baseByKey = new Map(base.filter((entry) => !(entry.literalBackslash || entry.invalidUtf8)).map((entry) => [overlayPathKey(entry.path), entry]));
    const baseByPath = new Map<string, ProviderEntry>();
    for (const entry of base) if (!entry.literalBackslash && !entry.invalidUtf8 && !baseByPath.has(entry.path)) baseByPath.set(entry.path, entry);
    return mergeOverlayEntries(overlay, base)
      .filter((entry) => entry.literalBackslash || entry.invalidUtf8 || !this.isHidden(entry.path))
      .map((entry) => {
        if (entry.literalBackslash || entry.invalidUtf8) return entry;
        const key = overlayPathKey(entry.path);
        if (!this.#written.has(key)) return entry;
        const statePath = this.#written.get(key);
        return (statePath ? baseByPath.get(statePath) : undefined) ?? baseByKey.get(key) ?? entry;
      });
  }

  private async hasPreferredFile(path: string, includeSelf: boolean, signal?: AbortSignal, cache?: ListingCache): Promise<boolean> {
    const parts = pathParts(path, true);
    if (!includeSelf) parts.pop();
    let current = "";
    for (const part of parts) {
      current = joinPath(current, part);
      const entry = await this.baseEntry(current, signal, cache) ?? await this.resolveOverlayEntry(current, signal, cache);
      if (entry && !entry.directory) return true;
    }
    return false;
  }

  private async resolveOverlayEntry(path: string, signal?: AbortSignal, cache?: ListingCache): Promise<ProviderEntry | undefined> {
    const parts = pathParts(path);
    let directory = "";
    let entry: ProviderEntry | undefined;
    for (let index = 0; index < parts.length; index += 1) {
      signal?.throwIfAborted();
      const requested = joinPath(directory, parts[index]!);
      const entries = await this.listProvider(this.#overlay, directory, signal, undefined, cache);
      entry = this.selectEntry(entries, parts[index]!, requested, cache) ?? undefined;
      if (!entry || (index < parts.length - 1 && !entry.directory)) return undefined;
      directory = entry.path;
    }
    return entry;
  }

  private selectEntry(entries: ProviderEntry[], name: string, path: string, cache?: ListingCache): ProviderEntry | null {
    if (!cache) return selectOverlayIdentityEntry(entries, name, path);
    let index = cache.indices.get(entries);
    if (!index) {
      index = new Map();
      for (const entry of entries) {
        const key = foldPath(entry.path.slice(entry.path.lastIndexOf("/") + 1));
        const group = index.get(key);
        if (group) group.push(entry);
        else index.set(key, [entry]);
      }
      cache.indices.set(entries, index);
    }
    return selectOverlayIdentityEntry(index.get(foldPath(name)) ?? [], name, path);
  }

  private listProvider(
    provider: FileProvider,
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
    cache?: ListingCache,
  ): Promise<ProviderEntry[]> {
    if (!cache) return abortableHostWait(provider.list(path, signal, onProgress), signal);
    let listings = cache.get(provider);
    if (!listings) {
      listings = new Map();
      cache.set(provider, listings);
    }
    let result = listings.get(path);
    if (!result) {
      result = abortableHostWait(
        provider instanceof OverlayFileProvider
          ? provider.listWithCache(path, signal, onProgress, cache)
          : provider.list(path, signal, onProgress),
        signal,
      );
      listings.set(path, result);
    }
    return result;
  }
}

function mergeOverlayEntries(
  base: readonly ProviderEntry[],
  overlay: readonly ProviderEntry[],
): ProviderEntry[] {
  const baseGroups = groupOverlayEntries(base);
  const overlayGroups = groupOverlayEntries(overlay);
  const keys = new Set([...baseGroups.keys(), ...overlayGroups.keys()]);
  const merged: ProviderEntry[] = [];
  for (const key of keys) {
    const group = overlayGroups.get(key) ?? baseGroups.get(key) ?? [];
    const exactPaths = new Map(group.map((entry) => [entry.path, entry]));
    merged.push(...exactPaths.values());
  }
  return merged.sort(compareEntries);
}

function groupOverlayEntries(entries: readonly ProviderEntry[]): Map<string, ProviderEntry[]> {
  const groups = new Map<string, ProviderEntry[]>();
  for (const entry of entries) {
    const key = (entry.literalBackslash || entry.invalidUtf8) ? `\0${entry.invalidUtf8 ? "utf8:" : "backslash:"}${foldPath(entry.path)}` : overlayPathKey(entry.path);
    const group = groups.get(key) ?? [];
    group.push(entry);
    groups.set(key, group);
  }
  return groups;
}
