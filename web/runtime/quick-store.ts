import { decodeNativePayload, encodeBase64, encodeNativePayload } from "./native-payload.js";
import {
  persistentProviderIdentities,
  providerPhysicalLockIdentity,
  withProviderWriteLock,
  type FileProvider,
} from "./provider.js";
import {
  assertQuickContinuationSize,
  MAX_QUICK_SAVE_BYTES,
} from "./continuation.js";
import { openIdbDatabase, runIdbTransaction, type IdbTransactionOperation } from "./idb.js";
import { resolveProviderPathForWrite } from "./project-file.js";
import { localProviderEntry } from "./provider-locks.js";
import { abortableHostWait, abortableTimer, linkAbortSignals } from "./runtime-helpers.js";
import { ConditionalWriteUnsupportedError, isWriteUncertain, type ProviderWriteRead } from "./provider-types.js";

export type QuickSaveMode = "auto" | "project" | "session" | "browser";

const QUICK_FILE_PATH = "sav/brera_quick.brq";
const DATABASE = "brera";
const STORE = "quick-saves";
const BROWSER_AUTHORITY_PREFIX = "\0brera-browser-authority\0";
const BROWSER_PENDING_PROJECT_PREFIX = "\0brera-pending-project\0";
interface LocalQuickSession {
  readonly key: string;
  readonly handle: FileSystemDirectoryHandle;
  readonly scope: string;
}

const session = new Map<string, { data: Uint8Array; sessionOnly: boolean; local?: LocalQuickSession }>();
const MAX_SESSION_ENTRIES = 32;
const MAX_SESSION_BYTES = MAX_QUICK_SAVE_BYTES * 2;
const QUICK_LOCK_TIMEOUT_MS = 30_000;
const DEFAULT_QUICK_OPERATION_TIMEOUT_MS = 120_000;
let sessionBytes = 0;

function nativeQuickStorage(): {
  readonly nonce: string;
  readonly read: NonNullable<typeof globalThis.breraDesktopReadQuickSave>;
  readonly write: NonNullable<typeof globalThis.breraDesktopWriteQuickSave>;
  readonly authoritative: NonNullable<typeof globalThis.breraDesktopQuickSaveAuthoritative>;
  readonly clearAuthority: NonNullable<typeof globalThis.breraDesktopClearQuickSaveAuthority>;
  readonly readJournal: NonNullable<typeof globalThis.breraDesktopReadQuickSaveJournal>;
  readonly writeJournal: NonNullable<typeof globalThis.breraDesktopWriteQuickSaveJournal>;
  readonly finalize: NonNullable<typeof globalThis.breraDesktopFinalizeQuickSave>;
  readonly discardJournal: NonNullable<typeof globalThis.breraDesktopDiscardQuickSaveJournal>;
} | null {
  const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
  const read = globalThis.breraDesktopReadQuickSave;
  const write = globalThis.breraDesktopWriteQuickSave;
  const authoritative = globalThis.breraDesktopQuickSaveAuthoritative;
  const clearAuthority = globalThis.breraDesktopClearQuickSaveAuthority;
  const readJournal = globalThis.breraDesktopReadQuickSaveJournal;
  const writeJournal = globalThis.breraDesktopWriteQuickSaveJournal;
  const finalize = globalThis.breraDesktopFinalizeQuickSave;
  const discardJournal = globalThis.breraDesktopDiscardQuickSaveJournal;
  return nonce && read && write && authoritative && clearAuthority && readJournal && writeJournal && finalize && discardJournal
    ? { nonce, read, write, authoritative, clearAuthority, readJournal, writeJournal, finalize, discardJournal }
    : null;
}

function decodeBase64(value: string): Uint8Array | null {
  try {
    const binary = atob(value);
    const data = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) data[index] = binary.charCodeAt(index);
    return data;
  } catch {
    return null;
  }
}

class QuickSaveConflictError extends Error {
  constructor() {
    super("quick save changed outside Brera; reload before saving again");
  }
}

class QuickSaveAliasConflictError extends QuickSaveConflictError {
  constructor(ambiguous = false) {
    super();
    this.message = ambiguous
      ? "a previous quick save belongs to a reused project path; choose the original project to recover it"
      : "conflicting quick saves for the same project";
  }
}

class ProjectSaveCommittedError extends Error {
  constructor(cause: unknown) {
    super("project quick save completed, but browser fallback state could not be synchronized", { cause });
  }
}

class BrowserQuickStorageError extends Error {
  constructor(cause: unknown) {
    super(`browser quick-save storage is unavailable: ${cause instanceof Error ? cause.message : String(cause)}`, { cause });
  }
}

class BrowserFallbackError extends Error {
  constructor(cause: unknown) {
    super(cause instanceof BrowserQuickStorageError ? cause.message : "browser quick save fallback failed", { cause });
  }
}

interface NativeQuickOwner {
  readonly nonce: string;
  readonly pageId: string;
  readonly tokens: ReadonlyMap<string, string>;
}

interface ObservedAlias {
  readonly digest: Uint8Array | null;
  readonly pending?: PendingProjectSave;
}

class NativeQuickLockError extends Error {}

class QuickSaveTimeoutError extends Error {
  constructor(message: string, options?: ErrorOptions) {
    super(message, options);
    this.name = "QuickSaveTimeoutError";
  }
}

class QuickSaveUncertainError extends Error {
  constructor(cause: unknown) {
    super("The Quick Save may have completed, but its result could not be confirmed. Reload or retry before saving again.", { cause });
    this.name = "QuickSaveUncertainError";
  }
}

interface QuickWriteState {
  dispatched: boolean;
}

function nativeForOwner(owner?: NativeQuickOwner): ReturnType<typeof nativeQuickStorage> {
  const native = nativeQuickStorage();
  if (!native && !owner) return null;
  if (!native || !owner || native.nonce !== owner.nonce || globalThis.__BRERA_DESKTOP_PAGE_ID__ !== owner.pageId) {
    throw new NativeQuickLockError("Desktop Quick Save session changed. Retry the operation.");
  }
  return native;
}

function ownerToken(owner: NativeQuickOwner | undefined, key: string): { token: string; pageId: string } {
  const token = owner?.tokens.get(key);
  if (!owner || !token) throw new NativeQuickLockError("Desktop Quick Save coordination is unavailable. Restart the app.");
  return { token, pageId: owner.pageId };
}

async function assertNativeQuickOwner(owner: NativeQuickOwner | undefined, key: string, signal?: AbortSignal): Promise<void> {
  if (!owner) return;
  const native = nativeForOwner(owner);
  const check = globalThis.breraDesktopCheckQuickSaveLock;
  if (!native || !check) throw new NativeQuickLockError("Desktop Quick Save coordination is unavailable. Restart the app.");
  const { token, pageId } = ownerToken(owner, key);
  if (!await abortableHostWait(check(key, token, pageId, native.nonce), signal)) {
    throw new NativeQuickLockError("Desktop Quick Save session changed. Retry the operation.");
  }
}

async function withNativeQuickTransactions<T>(
  keys: readonly string[],
  operation: (owner?: NativeQuickOwner) => Promise<T>,
  signal?: AbortSignal,
  drainOnAbort = false,
): Promise<T> {
  const native = nativeQuickStorage();
  if (!native) return operation();
  const pageId = globalThis.__BRERA_DESKTOP_PAGE_ID__;
  const lock = globalThis.breraDesktopTryLockQuickSave;
  const unlock = globalThis.breraDesktopUnlockQuickSave;
  if (!pageId || !lock || !unlock || !globalThis.breraDesktopCheckQuickSaveLock) {
    throw new NativeQuickLockError("Desktop Quick Save coordination is unavailable. Restart the app.");
  }
  const tokens = new Map<string, string>();
  const owner: NativeQuickOwner = { nonce: native.nonce, pageId, tokens };
  const release = async (releaseSignal?: AbortSignal): Promise<void> => {
    let failure: unknown;
    let failed = false;
    for (const token of [...tokens.values()].reverse()) {
      try {
        await abortableHostWait(unlock(token, pageId, native.nonce), releaseSignal);
      } catch (error) {
        if (!failed) failure = error;
        failed = true;
      }
    }
    if (failed) throw failure;
  };
  let active: Promise<T> | undefined;
  let settled = false;
  let detached = false;
  let failed = false;
  try {
    for (const key of [...new Set(keys)].sort()) {
      while (true) {
        signal?.throwIfAborted();
        nativeForOwner(owner);
        const request = lock(key, pageId, native.nonce);
        const token = await abortableHostWait(request, signal, (late) => {
          if (late) void unlock(late, pageId, native.nonce).catch(() => undefined);
        });
        if (token) {
          tokens.set(key, token);
          break;
        }
        if (signal) await abortableTimer(100, signal);
        else await new Promise<void>((resolve) => setTimeout(resolve, 100));
      }
    }
    signal?.throwIfAborted();
    active = Promise.resolve().then(() => operation(owner));
    void active.then(() => { settled = true; }, () => { settled = true; });
    const result = await abortableHostWait(active, signal);
    for (const key of tokens.keys()) await assertNativeQuickOwner(owner, key, signal);
    return result;
  } catch (error) {
    failed = true;
    if (signal?.aborted && active && !settled) {
      if (drainOnAbort) {
        await active.catch(() => undefined);
      } else {
        detached = true;
        const releaseAfterOperation = () => { void release().catch(() => undefined); };
        void active.then(releaseAfterOperation, releaseAfterOperation);
      }
    }
    throw error;
  } finally {
    if (!detached) {
      try {
        await release(drainOnAbort ? undefined : signal);
      } catch (error) {
        if (!failed && !signal?.aborted) {
          throw new NativeQuickLockError("Desktop Quick Save coordination could not be released. Restart the app.", { cause: error });
        }
      }
    }
  }
}

export class QuickStore {
  readonly #provider: FileProvider;
  readonly #key: string;
  readonly #aliases: readonly string[];
  readonly #ambiguousAliases: ReadonlySet<string>;
  readonly #nativePhysicalAliases: readonly string[];
  readonly #filePath: string;
  readonly #operationTimeoutMs: number;
  readonly #localSession: LocalQuickSession | undefined;

  constructor(provider: FileProvider, key: string, projectScope = "", aliases: readonly string[] = [], options: {
    readonly operationTimeoutMs?: number;
    readonly nativePhysicalAliases?: readonly string[];
    readonly ambiguousAliases?: readonly string[];
    readonly localSession?: LocalQuickSession;
  } = {}) {
    if (projectScope && !/^[a-f0-9]{64}$/.test(projectScope)) {
      throw new Error("invalid quick save project scope");
    }
    this.#provider = provider;
    this.#key = key;
    this.#operationTimeoutMs = options.operationTimeoutMs ?? DEFAULT_QUICK_OPERATION_TIMEOUT_MS;
    if (!Number.isSafeInteger(this.#operationTimeoutMs) || this.#operationTimeoutMs < 1 || this.#operationTimeoutMs > 0x7fff_ffff) {
      throw new RangeError("invalid Quick Save operation timeout");
    }
    this.#aliases = [...new Set(aliases)].filter((alias) => alias !== key);
    this.#ambiguousAliases = new Set(options.ambiguousAliases);
    this.#nativePhysicalAliases = options.nativePhysicalAliases ?? [];
    this.#localSession = options.localSession;
    this.#filePath = projectScope
      ? `sav/brera_quick_${projectScope}.brq`
      : QUICK_FILE_PATH;
  }

  async write(
    data: Uint8Array,
    mode: QuickSaveMode,
    memoryOnly: boolean,
    signal?: AbortSignal,
  ): Promise<string> {
    signal?.throwIfAborted();
    assertQuickContinuationSize(data);
    const local = this.#localSession;
    const sessionKey = local ? await localSessionKey(local, signal) : this.#key;
    const writeState: QuickWriteState = { dispatched: false };
    if (mode === "session") {
      signal?.throwIfAborted();
      if (!local && this.#aliases.length) await this.readAliases((key) => Promise.resolve(readSession(key)?.slice() ?? null), signal, true);
      rememberSession(sessionKey, data, true, local);
      return "session";
    }
    if (mode === "browser") {
      await this.withTransaction(
        async (owner, operationSignal) => {
          if (this.#aliases.length) await this.readAliases((key) => this.withAliasOwner(key, owner, operationSignal, (aliasOwner) => browserRead(key, operationSignal, aliasOwner)), operationSignal, true);
          await browserWrite(this.#key, data, false, operationSignal, owner, writeState);
        },
        signal,
        writeState,
      );
      signal?.throwIfAborted();
      rememberSession(sessionKey, data, false, local);
      return "browser";
    }
    if (memoryOnly) {
      signal?.throwIfAborted();
      if (!local && this.#aliases.length) await this.readAliases((key) => Promise.resolve(readSession(key, true)?.slice() ?? null), signal, true);
      rememberSession(sessionKey, data, true, local);
      return "session";
    }
    if (mode === "project" || mode === "auto") {
      try {
        const location = await this.withTransaction(
          async (owner, operationSignal) => {
            const aliases = new Map<string, ObservedAlias>();
            if (this.#aliases.length) await this.readAuto(operationSignal, aliases, owner);
            let projectWritten = false;
            let projectVerified = false;
            try {
              operationSignal.throwIfAborted();
              if (!this.#provider.writable) throw new Error("provider is read-only");
              const journal = await this.writeProject(data, writeState, operationSignal, owner);
              projectWritten = true;
              await this.verifyProjectSave(data, operationSignal);
              projectVerified = true;
              const cleanupSignal = AbortSignal.timeout(QUICK_LOCK_TIMEOUT_MS);
              await assertNativeQuickOwner(owner, this.#key, cleanupSignal);
              await finalizeProjectSave(this.#key, cleanupSignal, journal ?? undefined, owner);
              await this.clearSavedAliases(aliases, cleanupSignal, owner);
              operationSignal.throwIfAborted();
              return "project" as const;
            } catch (error) {
              if (
                operationSignal.aborted ||
                error instanceof QuickSaveConflictError
              ) throw error;
              if (isWriteUncertain(error)) throw new QuickSaveUncertainError(error);
              if (projectWritten) {
                if (!projectVerified) throw new QuickSaveUncertainError(error);
                throw new ProjectSaveCommittedError(error);
              }
              if (error instanceof NativeQuickLockError || mode === "project") throw error;
              writeState.dispatched = false;
              try {
                const previous = aliases.size ? await browserRead(this.#key, operationSignal, owner) : null;
                const alreadyCommitted = previous !== null && equalBytes(previous, data) &&
                  await browserAuthoritative(this.#key, operationSignal, owner);
                try {
                  await browserWrite(this.#key, data, true, operationSignal, owner, writeState);
                } catch (error) {
                  if (operationSignal.aborted && writeState.dispatched && !alreadyCommitted) {
                    const cleanupSignal = AbortSignal.timeout(QUICK_LOCK_TIMEOUT_MS);
                    const committed = await browserRead(this.#key, cleanupSignal, owner).then(async (current) =>
                      current !== null && equalBytes(current, data) && await browserAuthoritative(this.#key, cleanupSignal, owner)
                    ).catch(() => false);
                    if (committed) await this.clearSavedAliases(aliases, cleanupSignal, owner, true, true).catch(() => undefined);
                  }
                  throw error;
                }
                await this.clearSavedAliases(aliases, AbortSignal.timeout(QUICK_LOCK_TIMEOUT_MS), owner, true);
                operationSignal.throwIfAborted();
                return "browser" as const;
              } catch (fallback) {
                if (fallback instanceof QuickSaveConflictError) throw fallback;
                throw new BrowserFallbackError(fallback);
              }
            }
          },
          signal,
          writeState,
        );
        signal?.throwIfAborted();
        rememberSession(sessionKey, data, false, local);
        return location;
      } catch (error) {
        if (
          signal?.aborted ||
          error instanceof QuickSaveConflictError ||
          error instanceof ProjectSaveCommittedError ||
          error instanceof BrowserQuickStorageError ||
          error instanceof BrowserFallbackError ||
          error instanceof NativeQuickLockError ||
          error instanceof ConditionalWriteUnsupportedError ||
          error instanceof QuickSaveTimeoutError ||
          error instanceof QuickSaveUncertainError
        ) {
          throw error;
        }
        if (mode === "project") throw new Error("project folder is not writable");
        throw error;
      }
    }
    return mode satisfies never;
  }

  private async writeProject(data: Uint8Array, writeState: QuickWriteState, signal?: AbortSignal, owner?: NativeQuickOwner): Promise<string | null> {
    signal?.throwIfAborted();
    const { data: current, receipt, placeholder } = await this.reconcileProjectSave(signal, owner);
    signal?.throwIfAborted();
    if (current ? !this.#provider.writeFileIfUnchanged : !this.#provider.writeFileIfMissing) {
      throw new Error("project provider does not support conditional quick saves");
    }
    const journal = await prepareProjectSave(this.#key, data, placeholder ? null : current, signal, owner);
    const path = await abortableHostWait(resolveProviderPathForWrite(this.#provider, this.#filePath, signal), signal);
    await assertNativeQuickOwner(owner, this.#key, signal);
    writeState.dispatched = true;
    try {
      const written = current
        ? await this.#provider.writeFileIfUnchanged!(path, data, current, signal, receipt)
        : await this.#provider.writeFileIfMissing!(path, data, signal);
      if (written) return journal;
    } finally {
      this.#provider.releaseFileWriteOwnership?.(path, data);
    }
    writeState.dispatched = false;
    await this.resolveProjectConflict(journal, current, signal, owner);
    throw new QuickSaveConflictError();
  }

  private async resolveProjectConflict(journal: string | null, previous: Uint8Array | null, signal?: AbortSignal, owner?: NativeQuickOwner): Promise<void> {
    if (journal) {
      const stored = await this.readProjectFile(signal);
      if (stored && (!previous || !equalBytes(stored, previous))) {
        await finalizeProjectSave(this.#key, signal, journal, owner);
        return;
      }
    }
    if (!owner) await discardPendingProjectSave(this.#key, signal, journal ?? undefined, owner);
  }

  private async reconcileProjectSave(signal?: AbortSignal, owner?: NativeQuickOwner): Promise<ProviderWriteRead & { placeholder: boolean }> {
    const pending = await pendingProjectSave(this.#key, signal, owner);
    const read = await this.readProjectFileForWrite(signal);
    const stored = read.data;
    if (!pending) return { ...read, placeholder: false };
    const storedDigest = stored ? await digestBytes(stored) : null;
    switch (classifyPendingProjectSave(pending, storedDigest, stored)) {
      case "committed":
        await finalizeProjectSave(this.#key, signal, pending.journal, owner);
        break;
      case "unchanged":
        break;
      case "placeholder":
        return { ...read, placeholder: true };
      case "conflicted":
        await finalizeProjectSave(this.#key, signal, pending.journal, owner);
        break;
    }
    return { ...read, placeholder: false };
  }

  async read(mode: QuickSaveMode, memoryOnly: boolean, signal?: AbortSignal): Promise<Uint8Array | null> {
    signal?.throwIfAborted();
    if (mode === "session") return this.readSessionData(false, signal);
    if (mode === "browser") return this.withTransaction(
      (owner, operationSignal) => this.readAliases((key) => this.withAliasOwner(key, owner, operationSignal, (aliasOwner) => browserRead(key, operationSignal, aliasOwner)), operationSignal),
      signal,
    );
    if (memoryOnly) {
      const current = await this.readSessionData(true, signal);
      if (current) return current;
    }
    if (mode === "project") {
      const controller = new AbortController();
      const linked = linkAbortSignals(controller.signal, signal);
      const timer = setTimeout(() => controller.abort(new QuickSaveTimeoutError("Quick Load operation timed out. Retry.")), this.#operationTimeoutMs);
      try {
        return bounded(await abortableHostWait(this.readProjectFile(linked.signal), linked.signal));
      } finally {
        clearTimeout(timer);
        linked.cleanup();
      }
    }
    return this.withTransaction(
      (owner, operationSignal) => this.readAuto(operationSignal, undefined, owner),
      signal,
    );
  }

  private readSessionData(sessionOnly: boolean, signal?: AbortSignal): Promise<Uint8Array | null> {
    if (this.#localSession) return readLocalSession(this.#localSession, sessionOnly, signal);
    return this.readAliases((key) => Promise.resolve(readSession(key, sessionOnly)?.slice() ?? null), signal);
  }

  private withTransaction<T>(
    operation: (owner: NativeQuickOwner | undefined, signal: AbortSignal) => Promise<T>,
    signal?: AbortSignal,
    writeState?: QuickWriteState,
  ): Promise<T> {
    const nativeKeys = this.#nativePhysicalAliases.length === 0 ? [this.#key, ...this.#aliases] : [this.#key];
    return withQuickWriteLock(
      this.#provider.physicalWriteIdentity ?? this.#provider.identity,
      this.#filePath,
      operation,
      signal,
      nativeKeys,
      this.#nativePhysicalAliases,
      this.#operationTimeoutMs,
      writeState,
    );
  }

  private withAliasOwner<T>(
    key: string,
    owner: NativeQuickOwner | undefined,
    signal: AbortSignal | undefined,
    operation: (owner: NativeQuickOwner | undefined) => Promise<T>,
    drainOnAbort = false,
  ): Promise<T> {
    if (!owner || owner.tokens.has(key)) return operation(owner);
    nativeForOwner(owner);
    return withNativeQuickTransactions([key], operation, signal, drainOnAbort);
  }

  private async readAuto(signal?: AbortSignal, aliases?: Map<string, ObservedAlias>, owner?: NativeQuickOwner): Promise<Uint8Array | null> {
    if (!this.#aliases.length) return this.readAutoForKey(this.#key, signal, owner);

    const preflight = aliases ? new Map<string, PendingProjectSave | null>() : null;
    if (preflight) {
      for (const key of [this.#key, ...this.#aliases]) {
        if (this.#ambiguousAliases.has(key)) continue;
        preflight.set(key, await this.withAliasOwner(key, owner, signal, (aliasOwner) => pendingProjectSave(key, signal, aliasOwner)));
      }
    }
    let project: Uint8Array | null | undefined;
    const readProject = async (): Promise<Uint8Array | null> => {
      if (project === undefined) {
        try {
          project = await this.readProjectFile(signal);
        } catch (error) {
          signal?.throwIfAborted();
          if (!preflight || [...preflight.values()].some(Boolean) ||
            error instanceof NativeQuickLockError || error instanceof QuickSaveConflictError ||
            error instanceof QuickSaveTimeoutError || error instanceof QuickSaveUncertainError ||
            error instanceof BrowserQuickStorageError || error instanceof ConditionalWriteUnsupportedError ||
            isWriteUncertain(error)) throw error;
          project = null;
        }
      }
      return project;
    };
    const ignored = new Set<string>();
    const pendingAliases = new Set<string>();
    const readAuthority = async (key: string): Promise<Uint8Array | null> => this.withAliasOwner(key, owner, signal, async (aliasOwner) => {
      const pending = await pendingProjectSave(key, signal, aliasOwner);
      if (preflight && !samePendingProjectSave(pending, preflight.get(key) ?? null)) throw new QuickSaveAliasConflictError();
      if (pending) {
        const stored = await readProject();
        const digest = stored ? await digestBytes(stored) : null;
        const state = classifyPendingProjectSave(pending, digest, stored);
        if (state === "placeholder") {
          pendingAliases.add(key);
          const data = await browserRead(key, signal, aliasOwner);
          if (aliases && key !== this.#key) aliases.set(key, { digest: data ? await digestBytes(data) : null, pending });
          return bounded(data);
        }
        if (state !== "unchanged") {
          if (aliases) await finalizeProjectSave(key, signal, pending.journal, aliasOwner);
          else await finalizeProjectSave(key, signal, pending.journal, aliasOwner).catch(() => undefined);
          ignored.add(key);
          return null;
        }
        pendingAliases.add(key);
        if (aliases && key !== this.#key) {
          const data = await browserRead(key, signal, aliasOwner);
          aliases.set(key, { digest: data ? await digestBytes(data) : null, pending });
          return await browserAuthoritative(key, signal, aliasOwner) ? bounded(data) : null;
        }
      }
      return await browserAuthoritative(key, signal, aliasOwner) ? bounded(await browserRead(key, signal, aliasOwner)) : null;
    });

    let primary = await readAuthority(this.#key);
    if (!primary && !ignored.has(this.#key)) {
      const browser = await browserRead(this.#key, signal, owner);
      if (browser && !await readProject()) primary = bounded(browser);
    }
    if (primary && !aliases) return primary;
    let candidate: Uint8Array | null = null;
    const otherAliases: string[] = [];
    let ambiguous = false;
    for (const key of this.#aliases) {
      if (this.#ambiguousAliases.has(key)) {
        if (!aliases && !primary) {
          const data = await this.withAliasOwner(key, owner, signal, (aliasOwner) => browserRead(key, signal, aliasOwner));
          ambiguous ||= data !== null;
        }
        continue;
      }
      const data = await readAuthority(key);
      if (!data) {
        if (!ignored.has(key)) otherAliases.push(key);
        continue;
      }
      if (aliases && !pendingAliases.has(key)) aliases.set(key, { digest: await digestBytes(data) });
      if (!primary && candidate && !equalBytes(candidate, data)) throw new QuickSaveAliasConflictError();
      if (!primary && !candidate) candidate = data;
    }
    if (!primary && candidate) {
      for (const key of otherAliases) {
        const data = await this.withAliasOwner(key, owner, signal, (aliasOwner) => browserRead(key, signal, aliasOwner));
        if (data && !equalBytes(candidate, data) && !await readProject()) {
          bounded(data);
          throw new QuickSaveAliasConflictError();
        }
      }
    }
    const authority = primary ?? candidate;
    if (authority) return authority;
    const stored = await readProject();
    if (stored) return bounded(stored);
    const fallback = await this.readAliases((key) => ignored.has(key) ? Promise.resolve(null) : this.withAliasOwner(key, owner, signal, (aliasOwner) => browserRead(key, signal, aliasOwner)), signal, true);
    if (!fallback && ambiguous) throw new QuickSaveAliasConflictError(true);
    return fallback;
  }

  private async clearSavedAliases(aliases: ReadonlyMap<string, ObservedAlias>, signal?: AbortSignal, owner?: NativeQuickOwner, fallback = false, conflictsOnly = false): Promise<void> {
    for (const [key, observed] of aliases) {
      if (fallback && observed.pending) continue;
      await this.withAliasOwner(key, owner, signal, async (aliasOwner) => {
        const current = await browserRead(key, signal, aliasOwner);
        if (!equalOptionalDigest(current ? await digestBytes(current) : null, observed.digest)) {
          if (fallback && current && await browserAuthoritative(key, signal, aliasOwner)) {
            await browserWrite(this.#key, current, true, signal, owner);
          }
          throw new QuickSaveAliasConflictError();
        }
        const pending = await pendingProjectSave(key, signal, aliasOwner);
        if (!samePendingProjectSave(pending, observed.pending ?? null)) throw new QuickSaveAliasConflictError();
        if (pending) {
          await finalizeProjectSave(key, signal, pending.journal, aliasOwner);
        } else if (!conflictsOnly) await clearBrowserAuthority(key, signal, aliasOwner);
      }, true);
    }
  }

  private async readAliases(read: (key: string) => Promise<Uint8Array | null>, signal?: AbortSignal, ignoreAmbiguous = false): Promise<Uint8Array | null> {
    const primary = await read(this.#key);
    if (primary) return bounded(primary);
    let candidate: Uint8Array | null = null;
    let ambiguous = false;
    for (const key of this.#aliases) {
      signal?.throwIfAborted();
      if (ignoreAmbiguous && this.#ambiguousAliases.has(key)) continue;
      const data = await read(key);
      if (!data) continue;
      bounded(data);
      if (this.#ambiguousAliases.has(key)) {
        ambiguous = true;
        continue;
      }
      if (candidate && !equalBytes(candidate, data)) throw new QuickSaveAliasConflictError();
      candidate = data;
    }
    if (!candidate && ambiguous) throw new QuickSaveAliasConflictError(true);
    return candidate;
  }

  private async readAutoForKey(key: string, signal?: AbortSignal, owner?: NativeQuickOwner): Promise<Uint8Array | null> {
    const pending = await pendingProjectSave(key, signal, owner);
    let stored: Uint8Array | null | undefined;
    if (pending) {
      stored = await this.readProjectFile(signal);
      const storedDigest = stored ? await digestBytes(stored) : null;
      switch (classifyPendingProjectSave(pending, storedDigest, stored)) {
        case "committed":
          await finalizeProjectSave(key, signal, pending.journal, owner).catch(() => undefined);
          return bounded(stored);
        case "unchanged":
          break;
        case "placeholder":
          return bounded(await browserRead(key, signal, owner) ?? stored);
        case "conflicted":
          await finalizeProjectSave(key, signal, pending.journal, owner).catch(() => undefined);
          return bounded(stored);
      }
    }
    if (await browserAuthoritative(key, signal, owner)) {
      return bounded(await browserRead(key, signal, owner));
    }
    if (stored === undefined) stored = await this.readProjectFile(signal);
    return bounded(stored ?? await browserRead(key, signal, owner));
  }

  private async verifyProjectSave(data: Uint8Array, signal?: AbortSignal): Promise<void> {
    const controller = new AbortController();
    const abort = () => controller.abort(signal?.reason);
    const timeout = setTimeout(() => controller.abort(new DOMException("Quick Save verification timed out", "TimeoutError")), 30_000);
    if (signal?.aborted) abort();
    else signal?.addEventListener("abort", abort, { once: true });
    try {
      const stored = await abortableHostWait(this.readProjectFile(controller.signal), controller.signal);
      if (!stored || !equalBytes(stored, data)) throw new Error("project quick save could not be verified");
    } finally {
      clearTimeout(timeout);
      signal?.removeEventListener("abort", abort);
    }
  }

  private async readProjectFile(signal?: AbortSignal): Promise<Uint8Array | null> {
    signal?.throwIfAborted();
    const path = await abortableHostWait(resolveProviderPathForWrite(this.#provider, this.#filePath, signal), signal);
    const data = await abortableHostWait(
      this.#provider.readFileForWrite?.(path, signal) ?? this.#provider.readFile(path, signal),
      signal,
    );
    signal?.throwIfAborted();
    return data;
  }

  private async readProjectFileForWrite(signal?: AbortSignal): Promise<ProviderWriteRead> {
    signal?.throwIfAborted();
    const path = await abortableHostWait(resolveProviderPathForWrite(this.#provider, this.#filePath, signal), signal);
    const read = this.#provider.readFileForWriteWithReceipt
      ? await abortableHostWait(this.#provider.readFileForWriteWithReceipt(path, signal), signal)
      : { data: await abortableHostWait(this.#provider.readFileForWrite?.(path, signal) ?? this.#provider.readFile(path, signal), signal) };
    signal?.throwIfAborted();
    return read;
  }
}

async function withQuickWriteLock<T>(
  identity: string,
  filePath: string,
  operation: (owner: NativeQuickOwner | undefined, signal: AbortSignal) => Promise<T>,
  signal: AbortSignal | undefined,
  nativeKeys: readonly string[],
  nativePhysicalAliases: readonly string[],
  operationTimeoutMs: number,
  writeState?: QuickWriteState,
): Promise<T> {
  signal?.throwIfAborted();
  const controller = new AbortController();
  const abort = () => controller.abort(signal?.reason);
  signal?.addEventListener("abort", abort, { once: true });
  let entered = false;
  let timedOut = false;
  const expire = () => {
    timedOut = true;
    controller.abort(new DOMException("Quick Save operation timed out", "TimeoutError"));
  };
  let timer = setTimeout(expire, QUICK_LOCK_TIMEOUT_MS);
  const run = (owner?: NativeQuickOwner) => {
    entered = true;
    clearTimeout(timer);
    timer = setTimeout(expire, operationTimeoutMs);
    return operation(owner, controller.signal);
  };
  const active = (async () => {
    if (nativeQuickStorage()) {
      const physicalKeys = await Promise.all([identity, ...nativePhysicalAliases].map(async (value) => {
        const physical = await providerPhysicalLockIdentity(value, controller.signal);
        return quickKeyHash(`\0brera-quick-file\0${physical}\0${filePath}`);
      }));
      return withNativeQuickTransactions([...nativeKeys, ...physicalKeys], run, controller.signal);
    }
    return withProviderWriteLock(identity, `quick\0${filePath}`, () => run(), controller.signal);
  })();
  try {
    return await abortableHostWait(active, controller.signal);
  } catch (error) {
    if (timedOut && !signal?.aborted) {
      if (writeState?.dispatched) throw new QuickSaveUncertainError(error);
      throw new QuickSaveTimeoutError(entered ? "Quick Save operation timed out. Retry." : "Another Quick Save is still in progress. Retry.", { cause: error });
    }
    throw error;
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", abort);
  }
}

async function localSessionKey(local: LocalQuickSession, signal?: AbortSignal): Promise<string> {
  if (session.has(local.key)) return local.key;
  for (const [key, { local: prior }] of [...session]) {
    if (!prior || prior.scope !== local.scope) continue;
    const same = prior.handle === local.handle || (typeof local.handle.isSameEntry === "function" && await abortableHostWait(
      local.handle.isSameEntry(prior.handle).catch(() => false),
      signal,
    ));
    if (same && session.has(key)) return key;
  }
  return local.key;
}

async function readLocalSession(local: LocalQuickSession, sessionOnly: boolean, signal?: AbortSignal): Promise<Uint8Array | null> {
  return readSession(await localSessionKey(local, signal), sessionOnly)?.slice() ?? null;
}

function rememberSession(key: string, data: Uint8Array, sessionOnly: boolean, local?: LocalQuickSession): void {
  const previous = session.get(key);
  if (previous) sessionBytes -= previous.data.byteLength;
  const stored = data.slice();
  session.delete(key);
  session.set(key, { data: stored, sessionOnly, ...(local && { local }) });
  sessionBytes += stored.byteLength;
  while (session.size > MAX_SESSION_ENTRIES || sessionBytes > MAX_SESSION_BYTES) {
    const oldest = session.keys().next().value as string | undefined;
    if (oldest === undefined || oldest === key && session.size === 1) break;
    const removed = session.get(oldest);
    session.delete(oldest);
    sessionBytes -= removed?.data.byteLength ?? 0;
  }
}

function readSession(key: string, sessionOnly = false): Uint8Array | undefined {
  const entry = session.get(key);
  if (!entry || (sessionOnly && !entry.sessionOnly)) return undefined;
  session.delete(key);
  session.set(key, entry);
  return entry.data;
}

function bounded(data: Uint8Array | null): Uint8Array | null {
  if (data) assertQuickContinuationSize(data);
  return data;
}

export async function projectQuickKeys(
  identity: string,
  scope = "",
  nativeAliases: readonly string[] = [],
  canonicalIdentity?: string,
  ambiguousIdentities: readonly string[] = [],
): Promise<{ primary: string; aliases: string[]; ambiguous: string[] }> {
  const identities = await persistentProviderIdentities(identity);
  const extra = await Promise.all(nativeAliases.map(persistentProviderIdentities));
  const canonical = canonicalIdentity ? (await persistentProviderIdentities(canonicalIdentity)).primary : identities.primary;
  const values = new Set([canonical, identities.primary, ...identities.aliases, ...extra.flatMap(value => [value.primary, ...value.aliases])]);
  const [primary, ...aliases] = await Promise.all([...values].map(value => quickKeyHash(`${value}\0${scope}`)));
  const ambiguous = await Promise.all(ambiguousIdentities.map(async (value) => {
    const identity = await persistentProviderIdentities(value);
    return Promise.all([identity.primary, ...identity.aliases].map((alias) => quickKeyHash(`${alias}\0${scope}`)));
  }));
  return { primary: primary!, aliases, ambiguous: [...new Set(ambiguous.flat())].filter((key) => aliases.includes(key)) };
}

async function quickKeyHash(value: string): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(value));
  return [...new Uint8Array(digest)].map((byte) => byte.toString(16).padStart(2, "0")).join("");
}

export type QuickStorage = Pick<QuickStore, "read" | "write">;

export function createProjectQuickStorage(
  provider: FileProvider,
  identity: string,
  scope: string,
  native: { aliases: readonly string[]; canonical: string | undefined; ambiguous: readonly string[] },
): QuickStorage {
  const entry = localProviderEntry(identity);
  const local = entry && { handle: entry.handle, scope: `${entry.scope}\0${scope}`, key: `\0local-session\0${identity}\0${scope}` };
  const localStore = local && new QuickStore(provider, local.key, scope, [], { localSession: local });
  let durable: Promise<QuickStore> | undefined;
  const durableStore = (signal?: AbortSignal): Promise<QuickStore> => {
    durable ??= projectQuickKeys(identity, scope, native.aliases, native.canonical, native.ambiguous).then(
      (keys) => new QuickStore(provider, keys.primary, scope, keys.aliases, {
        nativePhysicalAliases: native.canonical ? [native.canonical] : [],
        ambiguousAliases: keys.ambiguous,
        ...(local && { localSession: local }),
      }),
      (error) => {
        durable = undefined;
        throw error;
      },
    );
    return abortableHostWait(durable, signal);
  };
  return {
    async write(data, mode, memoryOnly, signal) {
      const store = localStore && (mode === "session" || (memoryOnly && mode !== "browser"))
        ? localStore
        : await durableStore(signal);
      return store.write(data, mode, memoryOnly, signal);
    },
    async read(mode, memoryOnly, signal) {
      signal?.throwIfAborted();
      if (localStore && (mode === "session" || mode === "project")) return localStore.read(mode, memoryOnly, signal);
      if (local && mode === "auto" && memoryOnly) {
        const data = await readLocalSession(local, true, signal);
        if (data) return data;
        return (await durableStore(signal)).read(mode, false, signal);
      }
      return (await durableStore(signal)).read(mode, memoryOnly, signal);
    },
  };
}

export async function projectQuickKey(identity: string, scope = ""): Promise<string> {
  return (await projectQuickKeys(identity, scope)).primary;
}

async function browserWrite(key: string, data: Uint8Array, authoritative = false, signal?: AbortSignal, owner?: NativeQuickOwner, writeState?: QuickWriteState): Promise<void> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    const payload = await encodeNativePayload(data, signal);
    signal?.throwIfAborted();
    nativeForOwner(owner);
    const { token, pageId } = ownerToken(owner, key);
    if (writeState) writeState.dispatched = true;
    await native.write(key, payload, authoritative, token, pageId, native.nonce);
    signal?.throwIfAborted();
    return;
  }
  await browserQuickTransaction("readwrite", (store) => {
    if (writeState) writeState.dispatched = true;
    store.put(data, key);
    if (authoritative) store.put(Uint8Array.of(1), browserAuthorityKey(key));
    else store.delete(browserAuthorityKey(key));
    return store.delete(pendingProjectKey(key));
  }, signal);
}

async function browserRead(key: string, signal?: AbortSignal, owner?: NativeQuickOwner): Promise<Uint8Array | null> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    const value = await abortableHostWait(native.read(key, native.nonce), signal);
    signal?.throwIfAborted();
    if (!value) return null;
    return decodeNativePayload(value, MAX_QUICK_SAVE_BYTES, "quick save", signal);
  }
  const value = await browserQuickTransaction("readonly", (store) => store.get(key), signal);
  return value instanceof Uint8Array ? value : null;
}

async function browserAuthoritative(key: string, signal?: AbortSignal, owner?: NativeQuickOwner): Promise<boolean> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    const value = await abortableHostWait(native.authoritative(key, native.nonce), signal);
    signal?.throwIfAborted();
    return value;
  }
  const value = await browserQuickTransaction("readonly", (store) => store.get(browserAuthorityKey(key)), signal);
  return value instanceof Uint8Array && value.byteLength === 1 && value[0] === 1;
}

async function clearBrowserAuthority(key: string, signal?: AbortSignal, owner?: NativeQuickOwner): Promise<void> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    const { token, pageId } = ownerToken(owner, key);
    await native.clearAuthority(key, token, pageId, native.nonce);
  } else {
    await browserQuickTransaction("readwrite", (store) => store.delete(browserAuthorityKey(key)), signal);
  }
  signal?.throwIfAborted();
}

interface PendingProjectSave {
  readonly desired: Uint8Array;
  readonly previous: Uint8Array | null;
  readonly journal?: string;
}

function samePendingProjectSave(left: PendingProjectSave | null, right: PendingProjectSave | null): boolean {
  if (!left || !right) return left === right;
  return equalBytes(left.desired, right.desired) &&
    equalOptionalDigest(left.previous, right.previous) && left.journal === right.journal;
}

type PendingProjectSaveState = "committed" | "unchanged" | "placeholder" | "conflicted";

function classifyPendingProjectSave(
  pending: PendingProjectSave,
  storedDigest: Uint8Array | null,
  stored?: Uint8Array | null,
): PendingProjectSaveState {
  // Equal digests do not prove that a pending write committed.
  if (storedDigest && pending.previous &&
    equalBytes(storedDigest, pending.previous) && equalBytes(storedDigest, pending.desired)) {
    return "unchanged";
  }
  if (storedDigest && equalBytes(storedDigest, pending.desired)) return "committed";
  if (equalOptionalDigest(storedDigest, pending.previous)) {
    return "unchanged";
  }
  if (pending.previous === null && stored?.byteLength === 0) return "placeholder";
  return "conflicted";
}

async function prepareProjectSave(
  key: string,
  data: Uint8Array,
  previous: Uint8Array | null,
  signal?: AbortSignal,
  owner?: NativeQuickOwner,
): Promise<string | null> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    const record = JSON.stringify({
      version: 1,
      desired: encodeBase64(await digestBytes(data)),
      previous: previous ? encodeBase64(await digestBytes(previous)) : null,
      token: crypto.randomUUID(),
    });
    const { token, pageId } = ownerToken(owner, key);
    await native.writeJournal(key, record, token, pageId, native.nonce);
    signal?.throwIfAborted();
    return record;
  }
  const record = {
    version: 1,
    desired: await digestBytes(data),
    previous: previous ? await digestBytes(previous) : null,
  };
  await browserQuickTransaction("readwrite", (store) => store.put(record, pendingProjectKey(key)), signal);
  return null;
}

async function finalizeProjectSave(key: string, signal?: AbortSignal, expectedJournal?: string, owner?: NativeQuickOwner): Promise<void> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    if (!expectedJournal) throw new Error("missing native quick-save journal token");
    const { token, pageId } = ownerToken(owner, key);
    if (!await native.finalize(key, expectedJournal, token, pageId, native.nonce)) {
      throw new Error("quick save journal changed before finalization");
    }
    signal?.throwIfAborted();
    return;
  }
  await browserQuickTransaction("readwrite", (store) => {
    store.delete(browserAuthorityKey(key));
    return store.delete(pendingProjectKey(key));
  }, signal);
}

async function pendingProjectSave(key: string, signal?: AbortSignal, owner?: NativeQuickOwner): Promise<PendingProjectSave | null> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    const value = await abortableHostWait(native.readJournal(key, native.nonce), signal);
    signal?.throwIfAborted();
    return decodePendingProjectSave(value);
  }
  const value = await browserQuickTransaction("readonly", (store) => store.get(pendingProjectKey(key)), signal);
  if (!value || typeof value !== "object") return null;
  const record = value as { version?: unknown; desired?: unknown; previous?: unknown };
  if (record.version !== 1 || !(record.desired instanceof Uint8Array) || record.desired.byteLength !== 32) {
    return null;
  }
  if (record.previous !== null && (!(record.previous instanceof Uint8Array) || record.previous.byteLength !== 32)) {
    return null;
  }
  return { desired: record.desired, previous: record.previous };
}

async function discardPendingProjectSave(key: string, signal?: AbortSignal, expectedJournal?: string, owner?: NativeQuickOwner): Promise<void> {
  signal?.throwIfAborted();
  const native = nativeForOwner(owner);
  if (native) {
    if (!expectedJournal) return;
    const { token, pageId } = ownerToken(owner, key);
    if (!await native.discardJournal(key, expectedJournal, token, pageId, native.nonce)) {
      throw new QuickSaveConflictError();
    }
    signal?.throwIfAborted();
    return;
  }
  await browserQuickTransaction("readwrite", (store) => store.delete(pendingProjectKey(key)), signal);
}

function decodePendingProjectSave(value: string): PendingProjectSave | null {
  if (!value) return null;
  try {
    const record = JSON.parse(value) as { version?: unknown; desired?: unknown; previous?: unknown };
    const desired = typeof record.desired === "string" ? decodeBase64(record.desired) : null;
    const previous = record.previous === null ? null
      : typeof record.previous === "string" ? decodeBase64(record.previous) : undefined;
    if (record.version !== 1 || !desired || desired.byteLength !== 32 || previous === undefined
      || previous !== null && previous.byteLength !== 32) {
      throw new Error("invalid native quick-save journal");
    }
    return { desired, previous, journal: value };
  } catch {
    throw new Error("invalid native quick-save journal");
  }
}

function browserAuthorityKey(key: string): string {
  return `${BROWSER_AUTHORITY_PREFIX}${key}`;
}

function pendingProjectKey(key: string): string {
  return `${BROWSER_PENDING_PROJECT_PREFIX}${key}`;
}

async function digestBytes(data: Uint8Array): Promise<Uint8Array> {
  return new Uint8Array(await crypto.subtle.digest("SHA-256", data.slice().buffer));
}

function equalBytes(left: Uint8Array, right: Uint8Array): boolean {
  return left.byteLength === right.byteLength && left.every((value, index) => value === right[index]);
}

function equalOptionalDigest(left: Uint8Array | null, right: Uint8Array | null): boolean {
  return left === null ? right === null : right !== null && equalBytes(left, right);
}

async function browserQuickTransaction<T>(
  mode: IDBTransactionMode,
  operation: IdbTransactionOperation<T>,
  signal?: AbortSignal,
): Promise<T | undefined> {
  let database: IDBDatabase | undefined;
  try {
    database = await openIdbDatabase(DATABASE, {
      version: 1,
      ...(signal ? { signal } : {}),
      upgrade: ({ database }) => {
        if (!database.objectStoreNames.contains(STORE)) database.createObjectStore(STORE);
      },
    });
    const value = await runIdbTransaction(database, STORE, mode, operation, signal);
    signal?.throwIfAborted();
    return value;
  } catch (error) {
    signal?.throwIfAborted();
    throw new BrowserQuickStorageError(error);
  } finally {
    database?.close();
  }
}

declare global {
  interface FileSystemDirectoryHandle {
    getDirectoryHandle(
      name: string,
      options?: FileSystemGetDirectoryOptions,
    ): Promise<FileSystemDirectoryHandle>;
    getFileHandle(name: string, options?: FileSystemGetFileOptions): Promise<FileSystemFileHandle>;
  }

  interface FileSystemFileHandle {
    createWritable(): Promise<FileSystemWritableFileStream>;
  }
}
