import {
  ConditionalWriteUnsupportedError,
  markWriteUncertain,
  READ_WRITE_CAPABILITIES,
  type ProviderEntry,
  type ProviderProgressObserver,
  type ProviderRequestOptions,
  type ProviderScanReceipt,
  type ProviderSourceRevision,
  type ProviderWriteRead,
  type WebDavCleanupRecord,
} from "./provider-types.js";
import {
  parentPath,
  deduplicate,
  normalizePath,
  pathParts,
} from "./provider-paths.js";
import {
  HttpFileProvider,
  httpReceiptRevision,
  abortSignalInit,
  cancelResponseBody,
  MAX_DIRECTORY_RESPONSE_BYTES,
  readBoundedResponse,
  readBoundedTextResponse,
} from "./provider-http.js";
import { assertFileWriteSize, fileReadLimit } from "./provider-policy.js";
import { digestBytes, equalBytes } from "./provider-digest.js";
import { abortableHostWait } from "./runtime-helpers.js";
import {
  loadWebDavCleanups,
  saveWebDavCleanup,
  removeWebDavCleanup,
  webDavCleanupKey,
  withWebDavMutationLock,
  activeWebDavTemporaryCleanups,
  CLEANUP_REQUEST_TIMEOUT_MS,
  CLEANUP_RETRY_BASE_MS,
  CLEANUP_RETRY_LIMIT,
  CLEANUP_RETRY_MAX_MS,
  MAX_WEBDAV_CLEANUP_RECORDS,
  MAX_WEBDAV_OWNED_WRITE_BYTES,
  MAX_WEBDAV_OWNED_WRITES,
  TEMPORARY_CLEANUP_LEASE_MS,
  TEMPORARY_CLEANUP_LEASE_RENEW_MS,
  volatileWebDavCleanups,
} from "./provider-webdav-state.js";

class WebDavCleanupConflictError extends Error {}

function strongWriteEtag(value: string | null): string | null {
  const etag = value?.trim() ?? "";
  return /^"[\x21\x23-\x7e\x80-\xff]*"$/u.test(etag) ? etag : null;
}

export class WebDavFileProvider extends HttpFileProvider {
  override readonly kind = "webdav";
  override readonly capabilities = READ_WRITE_CAPABILITIES;
  override readonly writable = true;
  override async loadProjectFiles(options: ProviderRequestOptions = {}): Promise<null> {
    options.signal?.throwIfAborted();
    return null;
  }
  override async listProjectFiles(options: ProviderRequestOptions = {}): Promise<null> {
    options.signal?.throwIfAborted();
    return null;
  }
  override async captureSourceRevision(paths: readonly string[], options: ProviderRequestOptions = {}): Promise<ProviderSourceRevision> {
    const files = await this.captureFileRevision(paths, options);
    const receipt: ProviderScanReceipt = { kind: "files", files };
    return { receipt, revision: await httpReceiptRevision(receipt) };
  }
  readonly #ownedWrites = new Map<
    string,
    { readonly data: Uint8Array; readonly etag: string; readonly owner: WeakRef<Uint8Array> }
  >();
  #ownedWriteBytes = 0;
  readonly #conditionalReads = new WeakMap<object, { path: string; etag: string; digest: string }>();
  readonly #pendingCleanups = new Map<string, WebDavCleanupRecord>();
  readonly #cleanupJournalTails = new Map<string, Promise<void>>();
  readonly #activeTemporaryCleanups = new Set<string>();
  readonly #cleanupOwner = crypto.randomUUID();
  readonly #cleanupReady: Promise<void>;
  #cleanupTail: Promise<void> = Promise.resolve();
  #atomicWriteTail: Promise<void> = Promise.resolve();
  #cleanupScheduled = false;
  #cleanupLeaseTimer: ReturnType<typeof setTimeout> | null = null;
  #cleanupRetryTimer: ReturnType<typeof setTimeout> | null = null;
  #cleanupRetryAttempt = 0;
  #cleanupRetryNeeded = false;
  #cleanupJournalDurable = false;
  #cleanupJournalRetryTimer: ReturnType<typeof setTimeout> | null = null;
  #cleanupJournalRetryAttempt = 0;
  readonly #activeLeaseTimers = new Map<string, ReturnType<typeof setTimeout>>();

  constructor(root: string | URL, identity?: string) {
    super(root, identity);
    this.#cleanupReady = this.loadCleanupJournal();
    this.schedulePendingCleanups();
  }

  private async loadCleanupJournal(): Promise<void> {
    const result = await loadWebDavCleanups(this.identity);
    this.mergeCleanupJournal(result.entries);
    this.#cleanupJournalDurable = result.durable;
    if (!result.durable) this.scheduleCleanupJournalRetry();
  }

  private mergeCleanupJournal(entries: readonly WebDavCleanupRecord[]): void {
    for (const entry of entries) this.#pendingCleanups.set(entry.path, entry);
  }

  override async list(
    path: string,
    signal?: AbortSignal,
    onProgress?: ProviderProgressObserver,
  ): Promise<ProviderEntry[]> {
    signal?.throwIfAborted();
    const response = await fetch(this.url(path, true), {
      method: "PROPFIND",
      headers: { Depth: "1" },
      ...abortSignalInit(signal),
    });
    if (response.status === 404) {
      cancelResponseBody(response);
      return [];
    }
    if (!response.ok) {
      cancelResponseBody(response);
      if (response.status === 507 && response.headers.get("x-brera-error") === "directory-listing-too-large") {
        throw new Error(`Directory listing ${path || "/"} exceeds the native launcher limit. Split the directory if the game permits it.`);
      }
      throw new Error(`WebDAV PROPFIND ${response.status} for ${path || "/"}`);
    }
    return this.parseDav(
      await readBoundedTextResponse(
        response,
        `WebDAV directory ${path || "/"}`,
        MAX_DIRECTORY_RESPONSE_BYTES,
        onProgress,
      ),
      path,
    );
  }

  readFileForWrite(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    return this.readFile(path, signal);
  }

  async readFileForWriteWithReceipt(path: string, signal?: AbortSignal): Promise<ProviderWriteRead> {
    signal?.throwIfAborted();
    const response = await fetch(this.url(path, false), { cache: "no-store", ...abortSignalInit(signal) });
    if (response.status === 404) {
      cancelResponseBody(response);
      return { data: null };
    }
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`WebDAV GET ${response.status} for ${path}`);
    }
    const data = await readBoundedResponse(response, path, fileReadLimit(path));
    const etag = strongWriteEtag(response.headers.get("etag"));
    if (!etag) return { data };
    const digest = await digestBytes(data);
    signal?.throwIfAborted();
    const receipt = {};
    this.#conditionalReads.set(receipt, { path: normalizePath(path), etag, digest });
    return { data, receipt };
  }

  override async writeFile(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    this.schedulePendingCleanups();
    await this.writeFileResponse(path, data, signal);
  }

  private async ensureParentDirectories(path: string, signal?: AbortSignal): Promise<void> {
    const parts = pathParts(path);
    for (let index = 1; index < parts.length; index += 1) {
      const directory = parts.slice(0, index).join("/");
      const response = await fetch(this.url(directory, true), {
        method: "MKCOL",
        ...abortSignalInit(signal),
      });
      cancelResponseBody(response);
      if (!response.ok && response.status !== 405) {
        throw new Error(`WebDAV MKCOL ${response.status} for ${directory}`);
      }
    }
  }

  private async writeFileResponse(path: string, data: Uint8Array, signal?: AbortSignal): Promise<Response> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    this.forgetOwnedWrite(path);
    await this.ensureParentDirectories(path, signal);
    signal?.throwIfAborted();
    const response = await fetch(this.url(path, false), {
      method: "PUT",
      body: data.slice().buffer as ArrayBuffer,
      ...abortSignalInit(signal),
    }).catch((error: unknown) => {
      markWriteUncertain(error);
      throw error;
    });
    if (!response.ok) {
      cancelResponseBody(response);
      const error = new Error(`WebDAV PUT ${response.status} for ${path}`);
      if (response.status >= 500 || response.status === 408) markWriteUncertain(error);
      throw error;
    }
    cancelResponseBody(response);
    return response;
  }

  async writeFileIfUnchanged(
    path: string,
    data: Uint8Array,
    expected: Uint8Array,
    signal?: AbortSignal,
    receipt?: object,
  ): Promise<boolean> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    this.schedulePendingCleanups();
    const captured = receipt ? this.#conditionalReads.get(receipt) : undefined;
    if (receipt) this.#conditionalReads.delete(receipt);
    let etag = captured && captured.path === normalizePath(path) && captured.digest === await digestBytes(expected)
      ? captured.etag : null;
    if (!etag) {
      const current = await fetch(this.url(path, false), {
        cache: "no-store",
        ...abortSignalInit(signal),
      });
      if (current.status === 404) {
        cancelResponseBody(current);
        return false;
      }
      if (!current.ok) {
        cancelResponseBody(current);
        throw new Error(`WebDAV GET ${current.status} for ${path}`);
      }
      if (!equalBytes(await readBoundedResponse(current, path, fileReadLimit(path)), expected)) return false;
      const supplied = current.headers.get("etag");
      if (!supplied) throw new ConditionalWriteUnsupportedError(`WebDAV GET for ${path} did not provide an ETag`);
      etag = strongWriteEtag(supplied);
      if (!etag) throw new ConditionalWriteUnsupportedError(`WebDAV conditional writes require a strong ETag for ${path}`);
    }
    signal?.throwIfAborted();
    this.forgetOwnedWrite(path);
    const response = await fetch(this.url(path, false), {
      method: "PUT",
      headers: { "If-Match": etag },
      body: data.slice().buffer as ArrayBuffer,
      ...abortSignalInit(signal),
    }).catch((error: unknown) => {
      markWriteUncertain(error);
      throw error;
    });
    if (response.status === 412) {
      cancelResponseBody(response);
      return false;
    }
    if (!response.ok) {
      cancelResponseBody(response);
      const error = new Error(`WebDAV PUT ${response.status} for ${path}`);
      if (response.status >= 500 || response.status === 408) markWriteUncertain(error);
      throw error;
    }
    cancelResponseBody(response);
    const written = response.headers.get("etag");
    if (written) this.rememberOwnedWrite(path, data, written);
    return true;
  }

  async writeFileIfMissing(path: string, data: Uint8Array, signal?: AbortSignal): Promise<boolean> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    this.schedulePendingCleanups();
    await this.ensureParentDirectories(path, signal);
    signal?.throwIfAborted();
    const response = await fetch(this.url(path, false), {
      method: "PUT",
      headers: { "If-None-Match": "*" },
      body: data.slice().buffer as ArrayBuffer,
      ...abortSignalInit(signal),
    }).catch((error: unknown) => {
      markWriteUncertain(error);
      throw error;
    });
    if (response.status === 412) {
      cancelResponseBody(response);
      return false;
    }
    if (!response.ok) {
      cancelResponseBody(response);
      const error = new Error(`WebDAV PUT ${response.status} for ${path}`);
      if (response.status >= 500 || response.status === 408) markWriteUncertain(error);
      throw error;
    }
    cancelResponseBody(response);
    const written = response.headers.get("etag");
    if (written) this.rememberOwnedWrite(path, data, written);
    return true;
  }

  async deleteFileIfUnchanged(
    path: string,
    expected: Uint8Array,
    signal?: AbortSignal,
  ): Promise<boolean> {
    signal?.throwIfAborted();
    this.schedulePendingCleanups();
    const current = await this.currentFile(path, false, signal);
    if (!current || !equalBytes(current.data, expected)) return false;
    const result = await this.deleteIfMatch(path, current.etag, false, signal);
    if (result === "changed") return false;
    this.forgetOwnedWrite(path);
    return true;
  }

  override async deleteFile(path: string, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    this.schedulePendingCleanups();
    const operation = this.#atomicWriteTail.then(async () => {
      signal?.throwIfAborted();
      await this.#cleanupReady;
      signal?.throwIfAborted();
      await withWebDavMutationLock(
        this.identity,
        (assertOwned) => this.deleteFileNow(path, assertOwned, signal),
        signal,
      );
    });
    this.#atomicWriteTail = operation.catch(() => undefined);
    return abortableHostWait(operation, signal);
  }

  private async deleteFileNow(
    path: string,
    assertOwned: () => Promise<void>,
    signal?: AbortSignal,
  ): Promise<void> {
    const etag = await this.currentEtag(path, signal);
    if (etag === null) {
      this.forgetOwnedWrite(path);
      return;
    }
    await assertOwned();
    const result = await this.deleteIfMatch(path, etag, false, signal);
    if (result === "changed") {
      throw new Error(`WebDAV DELETE precondition failed for ${path}`);
    }
    this.forgetOwnedWrite(path);
  }

  async writeFileAtomic(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    let startedResolve!: () => void;
    const started = new Promise<void>((resolve) => {
      startedResolve = resolve;
    });
    const operation = this.#atomicWriteTail.then(async () => {
      startedResolve();
      signal?.throwIfAborted();
      await this.#cleanupReady;
      signal?.throwIfAborted();
      await withWebDavMutationLock(
        this.identity,
        (assertOwned) => this.writeFileAtomicNow(path, data, assertOwned, signal),
        signal,
      );
    });
    this.#atomicWriteTail = operation.catch(() => undefined);
    return signal
      ? abortableHostWait(started, signal).then(() => operation)
      : operation;
  }

  private async writeFileAtomicNow(
    path: string,
    data: Uint8Array,
    assertOwned: () => Promise<void>,
    signal?: AbortSignal,
  ): Promise<void> {
    this.schedulePendingCleanups();
    const temporary = `${path}.brera-${crypto.randomUUID()}.tmp`;
    const backup = `${temporary}.previous`;
    let movedDestination = false;
    let temporaryEtag: string | null = null;
    const desiredDigest = await digestBytes(data);
    let temporaryCleanup: WebDavCleanupRecord = {
      key: webDavCleanupKey(this.identity, temporary),
      provider: this.identity,
      path: temporary,
      target: path,
      etag: "",
      digest: desiredDigest,
      desiredDigest,
      phase: "temporary",
      owner: this.#cleanupOwner,
      leaseUntil: Date.now() + TEMPORARY_CLEANUP_LEASE_MS,
    };
    let backupCleanup: WebDavCleanupRecord | null = null;
    let finalMoveStarted = false;
    try {
      this.#activeTemporaryCleanups.add(temporary);
      activeWebDavTemporaryCleanups.set(temporaryCleanup.key, this.#cleanupOwner);
      this.ensureCleanupCapacity();
      await this.rememberCleanup(temporaryCleanup, true);
      this.holdTemporaryCleanup(temporaryCleanup);
      const temporaryResponse = await this.writeFileResponse(temporary, data, signal);
      temporaryEtag = await this.responseEtag(temporaryResponse, temporary, data, signal);
      temporaryCleanup = { ...temporaryCleanup, etag: temporaryEtag };
      await this.rememberCleanup(temporaryCleanup);
      this.forgetOwnedWrite(path);
      signal?.throwIfAborted();
      await assertOwned();
      const destination = await this.currentFile(path, false, signal);
      if (destination !== null) {
        this.ensureCleanupCapacity();
        backupCleanup = {
          key: webDavCleanupKey(this.identity, backup),
          provider: this.identity,
          path: backup,
          target: path,
          etag: destination.etag,
          digest: await digestBytes(destination.data),
          desiredDigest,
          phase: "prepared",
          owner: this.#cleanupOwner,
          leaseUntil: Date.now() + TEMPORARY_CLEANUP_LEASE_MS,
        };
        this.#activeTemporaryCleanups.add(backup);
        activeWebDavTemporaryCleanups.set(backupCleanup.key, this.#cleanupOwner);
        await this.rememberCleanup(backupCleanup, true);
        this.holdTemporaryCleanup(backupCleanup);
        await assertOwned();
        const backupResponse = await this.move(path, backup, "F", destination.etag, signal);
        movedDestination = true;
        backupCleanup = {
          ...backupCleanup,
          etag: await this.responseEtag(backupResponse, backup, destination.data, signal),
        };
        await this.rememberCleanup(backupCleanup);
      }
      signal?.throwIfAborted();
      await assertOwned();
      finalMoveStarted = true;
      const response = await this.move(temporary, path, "F", temporaryEtag, signal);
      const etag = response.headers.get("etag");
      if (etag) this.rememberOwnedWrite(path, data, etag);
      if (backupCleanup !== null) {
        this.releaseTemporaryCleanup(backupCleanup);
        backupCleanup = { ...backupCleanup, phase: "committed" };
        await this.rememberCleanup(backupCleanup);
      }
    } catch (error) {
      if (error instanceof WebDavCleanupConflictError) {
        if (backupCleanup !== null) this.releaseTemporaryCleanup(backupCleanup);
        this.releaseTemporaryCleanup(temporaryCleanup);
        this.schedulePendingCleanups();
        throw error;
      }
      if (finalMoveStarted && await this.committedAtomicWrite(path, data)) {
        if (backupCleanup !== null) {
          this.releaseTemporaryCleanup(backupCleanup);
          backupCleanup = { ...backupCleanup, phase: "committed" };
          await this.rememberCleanup(backupCleanup);
          await this.cleanupOrTrack(backupCleanup);
        }
        this.releaseTemporaryCleanup(temporaryCleanup);
        await this.forgetCleanup(temporaryCleanup);
        return;
      }
      const recovery: Error[] = [];
      if (backupCleanup !== null) this.releaseTemporaryCleanup(backupCleanup);
      if (movedDestination && backupCleanup !== null) {
        try {
          if (await this.restorePreparedBackup(backupCleanup)) {
            backupCleanup = { ...backupCleanup, phase: "restored" };
            await this.rememberCleanup(backupCleanup, true);
            await this.forgetCleanup(backupCleanup);
            backupCleanup = null;
            movedDestination = false;
          } else {
            backupCleanup = { ...backupCleanup, phase: "ambiguous" };
            await this.rememberCleanup(backupCleanup, true);
          }
        } catch (restoreError) {
          recovery.push(restoreError instanceof Error ? restoreError : new Error(String(restoreError)));
        }
      }
      this.releaseTemporaryCleanup(temporaryCleanup);
      const cleanup = await this.cleanupAtomicFailure(
        temporary,
        temporaryEtag,
        data,
        temporaryCleanup,
        movedDestination ? backupCleanup : null,
      );
      if (recovery.length || cleanup.length) {
        throw new AggregateError(
          [error, ...recovery, ...cleanup],
          `WebDAV atomic write failed; cleanup incomplete for ${path}`,
        );
      }
      throw error;
    }
    this.releaseTemporaryCleanup(temporaryCleanup);
    await this.forgetCleanup(temporaryCleanup);
    if (backupCleanup !== null) await this.cleanupOrTrack(backupCleanup);
  }

  private async cleanupAtomicFailure(
    temporary: string,
    temporaryEtag: string | null,
    temporaryData: Uint8Array,
    temporaryCleanup: WebDavCleanupRecord,
    backup: WebDavCleanupRecord | null,
  ): Promise<Error[]> {
    const cleanup: Error[] = [];
    if (backup !== null) await this.cleanupOrTrack(backup);
    if (temporaryEtag !== null) {
      try {
        if ((await this.deleteIfMatch(temporary, temporaryEtag, true)) === "changed") {
          await this.rememberCleanup({ ...temporaryCleanup, phase: "ambiguous" });
          cleanup.push(new Error(`WebDAV cleanup precondition failed for ${temporary}`));
        } else {
          await this.forgetCleanup(temporaryCleanup);
        }
      } catch (error) {
        cleanup.push(error instanceof Error ? error : new Error(String(error)));
      }
    }
    if (temporaryEtag === null) {
      const error = await this.cleanupUnknownTemporary(temporary, temporaryData);
      if (error) {
        if (error.message.startsWith("WebDAV cleanup could not verify temporary file")) {
          await this.rememberCleanup({ ...temporaryCleanup, phase: "ambiguous" });
        }
        cleanup.push(error);
      }
      else await this.forgetCleanup(temporaryCleanup);
    }
    return cleanup;
  }

  private async cleanupUnknownTemporary(
    path: string,
    data: Uint8Array,
  ): Promise<Error | null> {
    try {
      const current = await this.currentFile(path, true);
      if (current === null) return null;
      if (!equalBytes(current.data, data)) {
        return new Error(`WebDAV cleanup could not verify temporary file ${path}`);
      }
      const result = await this.deleteIfMatch(path, current.etag, true);
      return result === "changed" ? new Error(`WebDAV cleanup precondition failed for ${path}`) : null;
    } catch (error) {
      return error instanceof Error ? error : new Error(String(error));
    }
  }

  private async restorePreparedBackup(entry: WebDavCleanupRecord): Promise<boolean> {
    const target = await this.currentFile(entry.target, true);
    if (target !== null) return false;
    const backup = await this.currentFile(entry.path, true);
    if (backup === null || await digestBytes(backup.data) !== entry.digest) return false;
    const response = await this.webDavFetch(this.url(entry.path, false), {
      method: "MOVE",
      headers: {
        Destination: this.url(entry.target, false).href,
        Overwrite: "F",
        "If-Match": backup.etag,
      },
    }, true);
    if (response.status === 412) {
      cancelResponseBody(response);
      return false;
    }
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`WebDAV recovery MOVE ${response.status} for ${entry.target}`);
    }
    cancelResponseBody(response);
    return true;
  }

  private async responseEtag(
    response: Response,
    path: string,
    expected?: Uint8Array,
    signal?: AbortSignal,
  ): Promise<string> {
    const responseEtag = response.headers.get("etag");
    if (responseEtag) return responseEtag;
    if (expected) {
      const current = await fetch(this.url(path, false), {
        cache: "no-store",
        ...abortSignalInit(signal),
      });
      if (current.status === 404) {
        cancelResponseBody(current);
        throw new Error(`WebDAV write for ${path} disappeared`);
      }
      if (!current.ok) {
        cancelResponseBody(current);
        throw new Error(`WebDAV GET ${current.status} for ${path}`);
      }
      const etag = current.headers.get("etag");
      const stored = await readBoundedResponse(current, path, fileReadLimit(path));
      if (!etag || !equalBytes(stored, expected)) {
        throw new Error(`WebDAV write for ${path} changed before verification`);
      }
      return etag;
    }
    const etag = await this.currentEtag(path, signal);
    if (etag === null) throw new Error(`WebDAV write for ${path} did not persist an ETag`);
    return etag;
  }

  private async committedAtomicWrite(path: string, data: Uint8Array): Promise<boolean> {
    try {
      return await this.withCleanupTimeout(async (signal) => {
        const response = await fetch(this.url(path, false), { cache: "no-store", signal });
        if (!response.ok) {
          cancelResponseBody(response);
          return false;
        }
        const stored = await readBoundedResponse(response, path, fileReadLimit(path));
        if (!equalBytes(stored, data)) return false;
        const etag = response.headers.get("etag");
        if (etag) this.rememberOwnedWrite(path, data, etag);
        return true;
      });
    } catch {
      return false;
    }
  }

  private async cleanupOrTrack(entry: WebDavCleanupRecord): Promise<void> {
    try {
      if (entry.phase === "ambiguous") return;
      if (entry.phase === "temporary") {
        if (
          this.#activeTemporaryCleanups.has(entry.path) ||
          activeWebDavTemporaryCleanups.has(entry.key) ||
          (entry.leaseUntil !== undefined && entry.leaseUntil > Date.now())
        ) return;
        const temporary = await this.currentFile(entry.path, true);
        if (temporary === null) {
          await this.forgetCleanup(entry);
          return;
        }
        if (await digestBytes(temporary.data) !== entry.digest) {
          await this.rememberCleanup({ ...entry, phase: "ambiguous" });
          return;
        }
        const result = await this.deleteIfMatch(entry.path, temporary.etag, true);
        if (result === "changed") {
          await this.rememberCleanup({ ...entry, phase: "ambiguous" });
        } else if (result === "deleted" || result === "missing") {
          await this.forgetCleanup(entry);
        }
        return;
      }
      if (entry.phase === "restored") {
        const backup = await this.currentFile(entry.path, true);
        if (backup === null) {
          await this.forgetCleanup(entry);
        } else {
          await this.rememberCleanup({ ...entry, phase: "ambiguous" });
        }
        return;
      }
      if (
        entry.phase === "prepared" &&
        (
          this.#activeTemporaryCleanups.has(entry.path) ||
          activeWebDavTemporaryCleanups.has(entry.key) ||
          (entry.owner !== this.#cleanupOwner && (entry.leaseUntil ?? 0) > Date.now())
        )
      ) return;
      const target = await this.currentFile(entry.target, true);
      if (entry.phase === "prepared") {
        if (target === null) {
          if (await this.restorePreparedBackup(entry)) {
            const restored = { ...entry, phase: "restored" } satisfies WebDavCleanupRecord;
            await this.rememberCleanup(restored, true);
            await this.forgetCleanup(restored);
          } else await this.rememberCleanup({ ...entry, phase: "ambiguous" });
          return;
        }
        const targetDigest = await digestBytes(target.data);
        if (targetDigest === entry.desiredDigest) {
          entry = { ...entry, phase: "committed" };
          await this.rememberCleanup(entry);
        } else if (targetDigest === entry.digest) {
          const backup = await this.currentFile(entry.path, true);
          if (backup === null) {
            if (
              this.#activeTemporaryCleanups.has(entry.path) ||
              activeWebDavTemporaryCleanups.has(entry.key) ||
              entry.leaseUntil === undefined ||
              (entry.leaseUntil !== undefined && entry.leaseUntil > Date.now())
            ) return;
            await this.forgetCleanup(entry);
          }
          return;
        } else {
          await this.rememberCleanup({ ...entry, phase: "ambiguous" });
          return;
        }
      }
      const current = await this.currentFile(entry.path, true);
      if (current === null || current.etag !== entry.etag || await digestBytes(current.data) !== entry.digest) {
        await this.forgetCleanup(entry);
        return;
      }
      const result = await this.deleteIfMatch(entry.path, entry.etag, true);
      if (result === "deleted" || result === "missing" || result === "changed") await this.forgetCleanup(entry);
    } catch {
      this.#cleanupRetryNeeded = true;
      if (!this.#cleanupScheduled) this.scheduleCleanupRetry();
    }
  }

  private async retryPendingCleanups(): Promise<void> {
    await this.#cleanupReady;
    const retry = this.#cleanupTail.then(() =>
      withWebDavMutationLock(this.identity, () => this.retryKnownCleanups()));
    this.#cleanupTail = retry.catch(() => undefined);
    await retry;
  }

  private schedulePendingCleanups(): void {
    if (this.#cleanupScheduled) return;
    if (this.#cleanupRetryTimer !== null) {
      clearTimeout(this.#cleanupRetryTimer);
      this.#cleanupRetryTimer = null;
    }
    this.#cleanupScheduled = true;
    this.#cleanupRetryNeeded = false;
    void this.retryPendingCleanups().catch(() => {
      this.#cleanupRetryNeeded = true;
    }).finally(() => {
      this.#cleanupScheduled = false;
      if (this.#cleanupRetryNeeded) this.scheduleCleanupRetry();
      else this.#cleanupRetryAttempt = 0;
      this.scheduleCleanupLeaseRetry();
    });
  }

  private scheduleCleanupRetry(): void {
    if (
      this.#cleanupRetryTimer !== null ||
      this.#cleanupRetryAttempt >= CLEANUP_RETRY_LIMIT
    ) return;
    const delay = Math.min(
      CLEANUP_RETRY_BASE_MS * 2 ** this.#cleanupRetryAttempt,
      CLEANUP_RETRY_MAX_MS,
    );
    this.#cleanupRetryAttempt += 1;
    const timer = setTimeout(() => {
      if (this.#cleanupRetryTimer !== timer) return;
      this.#cleanupRetryTimer = null;
      this.schedulePendingCleanups();
    }, delay);
    (timer as unknown as { unref?: () => void }).unref?.();
    this.#cleanupRetryTimer = timer;
  }

  private scheduleCleanupJournalRetry(): void {
    if (
      this.#cleanupJournalDurable ||
      this.#cleanupJournalRetryTimer !== null ||
      typeof globalThis.indexedDB === "undefined"
    ) return;
    const delay = Math.min(
      CLEANUP_RETRY_BASE_MS * 2 ** this.#cleanupJournalRetryAttempt,
      CLEANUP_RETRY_MAX_MS,
    );
    this.#cleanupJournalRetryAttempt += 1;
    const provider = new WeakRef(this);
    const timer = setTimeout(() => {
      const current = provider.deref();
      if (!current || current.#cleanupJournalRetryTimer !== timer) return;
      current.#cleanupJournalRetryTimer = null;
      void loadWebDavCleanups(current.identity).then((result) => {
        current.mergeCleanupJournal(result.entries);
        if (result.durable) {
          current.#cleanupJournalDurable = true;
          current.#cleanupJournalRetryAttempt = 0;
          if (current.#cleanupScheduled) current.#cleanupRetryNeeded = true;
          else current.schedulePendingCleanups();
        } else {
          current.scheduleCleanupJournalRetry();
        }
      }).catch(() => {
        current.scheduleCleanupJournalRetry();
      });
    }, delay);
    (timer as unknown as { unref?: () => void }).unref?.();
    this.#cleanupJournalRetryTimer = timer;
  }

  private async retryKnownCleanups(): Promise<void> {
    for (const entry of this.#pendingCleanups.values()) {
      await this.cleanupOrTrack(entry);
    }
  }

  private async rememberCleanup(
    entry: WebDavCleanupRecord,
    durable = false,
  ): Promise<void> {
    return this.withCleanupJournal(entry.key, () => this.saveCleanup(entry, durable));
  }

  private async withCleanupJournal(key: string, action: () => Promise<void>): Promise<void> {
    const previous = this.#cleanupJournalTails.get(key) ?? Promise.resolve();
    const current = previous.catch(() => undefined).then(action);
    this.#cleanupJournalTails.set(key, current);
    try {
      await current;
    } finally {
      if (this.#cleanupJournalTails.get(key) === current) this.#cleanupJournalTails.delete(key);
    }
  }

  private async saveCleanup(entry: WebDavCleanupRecord, durable: boolean): Promise<void> {
    const pending = this.#pendingCleanups.get(entry.path);
    if (pending && this.#activeTemporaryCleanups.has(entry.path) && pending.owner !== this.#cleanupOwner) {
      throw new WebDavCleanupConflictError("WebDAV cleanup journal changed in another session");
    }
    if (entry.updatedAt === undefined && pending?.key === entry.key && pending.updatedAt !== undefined) {
      entry = { ...entry, updatedAt: pending.updatedAt };
    }
    const saved = await saveWebDavCleanup(entry);
    this.#pendingCleanups.set(saved.entry.path, saved.entry);
    if (!saved.accepted) {
      throw new WebDavCleanupConflictError("WebDAV cleanup journal changed in another session");
    }
    if (saved.durable || !durable) {
      this.scheduleCleanupLeaseRetry();
      return;
    }
    this.#pendingCleanups.delete(entry.path);
    volatileWebDavCleanups.delete(entry.key);
    throw new Error("durable WebDAV cleanup journal is unavailable");
  }

  private ensureCleanupCapacity(): void {
    if (this.#pendingCleanups.size < MAX_WEBDAV_CLEANUP_RECORDS) return;
    const entries = [...this.#pendingCleanups.values()]
      .map((entry) => `${entry.target} (${entry.path})`)
      .join(", ");
    throw new Error(`WebDAV cleanup requires manual recovery before another atomic write: ${entries}`);
  }

  private async forgetCleanup(entry: WebDavCleanupRecord): Promise<void> {
    return this.withCleanupJournal(entry.key, async () => {
      const current = this.#pendingCleanups.get(entry.path) ?? entry;
      const retained = await removeWebDavCleanup(current);
      if (retained) this.#pendingCleanups.set(retained.path, retained);
      else this.#pendingCleanups.delete(entry.path);
      this.scheduleCleanupLeaseRetry();
    });
  }

  private releaseTemporaryCleanup(entry: WebDavCleanupRecord): void {
    this.#activeTemporaryCleanups.delete(entry.path);
    if (activeWebDavTemporaryCleanups.get(entry.key) === this.#cleanupOwner) {
      activeWebDavTemporaryCleanups.delete(entry.key);
    }
    const timer = this.#activeLeaseTimers.get(entry.key);
    if (timer !== undefined) clearTimeout(timer);
    this.#activeLeaseTimers.delete(entry.key);
  }

  private holdTemporaryCleanup(entry: WebDavCleanupRecord): void {
    const previous = this.#activeLeaseTimers.get(entry.key);
    if (previous !== undefined) clearTimeout(previous);
    const delay = Math.min(TEMPORARY_CLEANUP_LEASE_RENEW_MS, TEMPORARY_CLEANUP_LEASE_MS / 2);
    const timer = setTimeout(() => {
      this.#activeLeaseTimers.delete(entry.key);
      void this.renewTemporaryCleanup(entry.key);
    }, delay);
    (timer as unknown as { unref?: () => void }).unref?.();
    this.#activeLeaseTimers.set(entry.key, timer);
  }

  private async renewTemporaryCleanup(key: string): Promise<void> {
    await this.withCleanupJournal(key, async () => {
      const entry = [...this.#pendingCleanups.values()].find((candidate) => candidate.key === key);
      if (
        !entry ||
        (entry.phase !== "temporary" && entry.phase !== "prepared") ||
        entry.owner !== this.#cleanupOwner ||
        !this.#activeTemporaryCleanups.has(entry.path)
      ) return;
      const renewed = { ...entry, leaseUntil: Date.now() + TEMPORARY_CLEANUP_LEASE_MS };
      try {
        await this.saveCleanup(renewed, true);
      } catch {
        // Retry only while the original write still owns the lease.
      }
      const current = this.#pendingCleanups.get(entry.path);
      if (this.#activeTemporaryCleanups.has(entry.path) && current?.owner === this.#cleanupOwner) {
        this.holdTemporaryCleanup(current);
      }
    });
  }

  private scheduleCleanupLeaseRetry(): void {
    if (this.#cleanupLeaseTimer !== null) {
      clearTimeout(this.#cleanupLeaseTimer);
      this.#cleanupLeaseTimer = null;
    }
    const now = Date.now();
    const leaseUntil = [...this.#pendingCleanups.values()]
      .filter((entry) =>
        (entry.phase === "temporary" || entry.phase === "prepared") &&
        (entry.leaseUntil ?? 0) > now)
      .map((entry) => entry.leaseUntil!)
      .sort((left, right) => left - right)[0];
    if (leaseUntil === undefined) return;
    const timer = setTimeout(() => {
      this.#cleanupLeaseTimer = null;
      this.schedulePendingCleanups();
    }, Math.max(0, leaseUntil - now));
    (timer as unknown as { unref?: () => void }).unref?.();
    this.#cleanupLeaseTimer = timer;
  }

  private async deleteIfMatch(
    path: string,
    etag: string,
    cleanup = false,
    signal?: AbortSignal,
  ): Promise<"deleted" | "missing" | "changed"> {
    const response = await this.webDavFetch(this.url(path, false), {
      method: "DELETE",
      headers: { "If-Match": etag },
      ...abortSignalInit(signal),
    }, cleanup).catch((error: unknown) => {
      markWriteUncertain(error);
      throw error;
    });
    if (response.status === 404) {
      cancelResponseBody(response);
      return "missing";
    }
    if (response.status === 412) {
      cancelResponseBody(response);
      return "changed";
    }
    if (!response.ok) {
      cancelResponseBody(response);
      const error = new Error(`WebDAV DELETE ${response.status} for ${path}`);
      if (response.status >= 500 || response.status === 408) markWriteUncertain(error);
      throw error;
    }
    cancelResponseBody(response);
    return "deleted";
  }

  private async currentEtag(path: string, signal?: AbortSignal): Promise<string | null> {
    const response = await fetch(this.url(path, false), {
      method: "HEAD",
      cache: "no-store",
      ...abortSignalInit(signal),
    });
    if (response.status === 404) {
      cancelResponseBody(response);
      return null;
    }
    const etag = response.headers.get("etag");
    if (response.ok && etag) {
      cancelResponseBody(response);
      return etag;
    }
    cancelResponseBody(response);
    const current = await fetch(this.url(path, false), {
      cache: "no-store",
      ...abortSignalInit(signal),
    });
    if (current.status === 404) {
      cancelResponseBody(current);
      return null;
    }
    if (!current.ok) {
      cancelResponseBody(current);
      throw new Error(`WebDAV GET ${current.status} for ${path}`);
    }
    const getEtag = current.headers.get("etag");
    if (getEtag) {
      await current.body?.cancel().catch(() => undefined);
      return getEtag;
    }
    await current.body?.cancel().catch(() => undefined);
    const propfind = await fetch(this.url(path, false), {
      method: "PROPFIND",
      headers: { Depth: "0" },
      ...abortSignalInit(signal),
    });
    if (propfind.status === 404) {
      cancelResponseBody(propfind);
      return null;
    }
    if (!propfind.ok) {
      cancelResponseBody(propfind);
      throw new Error(`WebDAV PROPFIND ${propfind.status} for ${path}`);
    }
    const propfindEtag = this.parseDavEtag(
      await readBoundedTextResponse(propfind, `WebDAV metadata ${path}`, MAX_DIRECTORY_RESPONSE_BYTES),
      path,
    );
    if (!propfindEtag) throw new Error(`WebDAV did not provide an ETag for ${path}`);
    return propfindEtag;
  }

  private async currentFile(
    path: string,
    cleanup = false,
    signal?: AbortSignal,
  ): Promise<{ readonly etag: string; readonly data: Uint8Array } | null> {
    const read = async (requestSignal?: AbortSignal) => {
      const response = await fetch(this.url(path, false), {
        cache: "no-store",
        ...(requestSignal ? { signal: requestSignal } : {}),
      });
      if (response.status === 404) {
        cancelResponseBody(response);
        return null;
      }
      if (!response.ok) {
        cancelResponseBody(response);
        throw new Error(`WebDAV GET ${response.status} for ${path}`);
      }
      const etag = response.headers.get("etag");
      const data = await readBoundedResponse(response, path, fileReadLimit(path));
      if (!etag) throw new Error(`WebDAV GET for ${path} did not provide an ETag`);
      return { etag, data };
    };
    return cleanup ? this.withCleanupTimeout(read) : read(signal);
  }

  private async webDavFetch(
    input: URL,
    init: RequestInit,
    cleanup: boolean,
  ): Promise<Response> {
    if (!cleanup) return fetch(input, init);
    const { signal: _signal, ...cleanupInit } = init;
    return this.withCleanupTimeout((signal) => fetch(input, { ...cleanupInit, signal }));
  }

  private async withCleanupTimeout<T>(
    operation: (signal: AbortSignal) => Promise<T>,
  ): Promise<T> {
    const controller = new AbortController();
    const timeout = setTimeout(() => controller.abort(), CLEANUP_REQUEST_TIMEOUT_MS);
    try {
      return await operation(controller.signal);
    } finally {
      clearTimeout(timeout);
    }
  }

  private async move(
    source: string,
    destination: string,
    overwrite: "F" | "T",
    ifMatch?: string,
    signal?: AbortSignal,
  ): Promise<Response> {
    const response = await fetch(this.url(source, false), {
      method: "MOVE",
      headers: {
        Destination: this.url(destination, false).href,
        Overwrite: overwrite,
        ...(ifMatch ? { "If-Match": ifMatch } : {}),
      },
      ...abortSignalInit(signal),
    });
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`WebDAV MOVE ${response.status} for ${destination}`);
    }
    cancelResponseBody(response);
    return response;
  }

  async restoreFileIfOwned(
    path: string,
    data: Uint8Array,
    written: Uint8Array,
    signal?: AbortSignal,
  ): Promise<boolean> {
    signal?.throwIfAborted();
    assertFileWriteSize(path, data);
    const owned = this.#ownedWrites.get(path);
    if (!owned || !equalBytes(owned.data, written)) return false;
    const response = await fetch(this.url(path, false), {
      method: "PUT",
      headers: { "If-Match": owned.etag },
      body: data.slice().buffer as ArrayBuffer,
      ...abortSignalInit(signal),
    });
    if (response.status === 412) {
      cancelResponseBody(response);
      this.forgetOwnedWrite(path);
      return false;
    }
    if (!response.ok) {
      cancelResponseBody(response);
      throw new Error(`WebDAV rollback PUT ${response.status} for ${path}`);
    }
    cancelResponseBody(response);
    this.forgetOwnedWrite(path);
    return true;
  }

  releaseFileWriteOwnership(path: string, written: Uint8Array): void {
    const owned = this.#ownedWrites.get(path);
    if (owned?.owner.deref() === written) this.forgetOwnedWrite(path);
  }

  private rememberOwnedWrite(path: string, data: Uint8Array, etag: string): void {
    this.forgetOwnedWrite(path);
    const strong = strongWriteEtag(etag);
    if (!strong) return;
    const stored = data.slice();
    this.#ownedWrites.set(path, { data: stored, etag: strong, owner: new WeakRef(data) });
    this.#ownedWriteBytes += stored.byteLength;
    while (
      this.#ownedWrites.size > MAX_WEBDAV_OWNED_WRITES ||
      this.#ownedWriteBytes > MAX_WEBDAV_OWNED_WRITE_BYTES
    ) {
      const oldest = this.#ownedWrites.keys().next().value as string | undefined;
      if (oldest === undefined || oldest === path && this.#ownedWrites.size === 1) break;
      this.forgetOwnedWrite(oldest);
    }
  }

  private forgetOwnedWrite(path: string): void {
    const owned = this.#ownedWrites.get(path);
    if (!owned) return;
    this.#ownedWrites.delete(path);
    this.#ownedWriteBytes -= owned.data.byteLength;
  }

  private parseDav(xml: string, directory: string): ProviderEntry[] {
    const document = new DOMParser().parseFromString(xml, "application/xml");
    if (document.querySelector("parsererror")) throw new Error("invalid WebDAV response");
    const current = normalizePath(directory, true);
    const entries: ProviderEntry[] = [];
    for (const response of document.getElementsByTagNameNS("*", "response")) {
      const href = response.getElementsByTagNameNS("*", "href")[0]?.textContent;
      if (!href) continue;
      let url: URL;
      try {
        url = new URL(href, this.root);
      } catch {
        continue;
      }
      const directory = response.getElementsByTagNameNS("*", "collection").length > 0;
      const path = this.relativePath(url, true, directory, current);
      if (!path || path === current) continue;
      if (parentPath(path) !== current) continue;
      entries.push({
        path,
        directory,
        ...(this.invalidUtf8(url) ? { invalidUtf8: true } : {}),
        ...(path.includes("\\") ? { literalBackslash: true } : {}),
      });
    }
    return deduplicate(entries);
  }

  private parseDavEtag(xml: string, path: string): string | null {
    const document = new DOMParser().parseFromString(xml, "application/xml");
    if (document.querySelector("parsererror")) throw new Error("invalid WebDAV response");
    const normalized = normalizePath(path);
    for (const response of document.getElementsByTagNameNS("*", "response")) {
      const href = response.getElementsByTagNameNS("*", "href")[0]?.textContent;
      if (!href) continue;
      let url: URL;
      try {
        url = new URL(href, this.root);
      } catch {
        continue;
      }
      if (this.relativePath(url) !== normalized) continue;
      const etag = response.getElementsByTagNameNS("*", "getetag")[0]?.textContent?.trim();
      if (etag) return etag;
    }
    return null;
  }
}
