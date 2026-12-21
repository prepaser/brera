const DATABASE = "brera-compile-artifacts";
const STORE = "programs";
const META_STORE = "metadata";
const VERSION = 1;
const MAX_ARTIFACTS = 8;
export const MAX_COMPILE_ARTIFACT_BYTES = 512 * 1024 * 1024;
const MAX_COMPILE_CACHE_BYTES = 512 * 1024 * 1024;
const HASH_CONCURRENCY = 4;
const SHA256_BYTES = 32;
const CACHE_KEY_NAMESPACE = "bundle-snapshot";
const COUNTER_KEY = ["state", "counter"];
import {
  deleteIdbDatabase,
  openIdbDatabase,
  runIdbTransaction,
} from "./idb.js";
import { abortableHostWait, timeBudget } from "./runtime-helpers.js";
import { hasIsolatedSurrogate, type CompileSourceDescriptor, type ProgramSource } from "./protocol.js";

const artifactBlobs = new WeakMap<Uint8Array, Blob>();

export function compileArtifactBlob(bytes: Uint8Array): Blob {
  return artifactBlobs.get(bytes) ?? new Blob([bytes as Uint8Array<ArrayBuffer>]);
}

export class CompileArtifactCache {
  async hashSources(sources: readonly ProgramSource[], signal?: AbortSignal) {
    throwIfAborted(signal);
    const encoder = new TextEncoder();
    const descriptors = new Array<CompileSourceDescriptor>(sources.length);
    const digests = new Uint8Array(sources.length * SHA256_BYTES);
    let next = 0;
    const checkpoint = timeBudget();
    await Promise.all(
      Array.from(
        { length: Math.min(HASH_CONCURRENCY, sources.length) },
        async () => {
          while (next < sources.length) {
            const index = next++;
            await checkpoint(signal);
            const { path, layer, text: source } = sources[index]!;
            if (typeof source !== "string") throw new Error("streamed compile sources must be strings");
            if (hasIsolatedSurrogate(source)) {
              throw new Error(`compile source ${index} must contain valid Unicode text`);
            }
            const bytes = encoder.encode(source);
            descriptors[index] = { path, layer, bytes: bytes.byteLength };
            const digest = await abortableHostWait(
              crypto.subtle.digest("SHA-256", bytes),
              signal,
            );
            throwIfAborted(signal);
            digests.set(new Uint8Array(digest), index * SHA256_BYTES);
          }
        },
      ),
    );
    return { descriptors, digests };
  }

  async streamedKey(metadata: Uint8Array, digests: Uint8Array, signal?: AbortSignal): Promise<string> {
    throwIfAborted(signal);
    const payload = new Uint8Array(metadata.byteLength + digests.byteLength);
    payload.set(metadata);
    payload.set(digests, metadata.byteLength);
    const digest = await abortableHostWait(crypto.subtle.digest("SHA-256", payload), signal);
    throwIfAborted(signal);
    return `${CACHE_KEY_NAMESPACE}:${__BRERA_CORE_HASH__}:${hex(new Uint8Array(digest))}`;
  }

  async get(key: string, signal?: AbortSignal): Promise<Uint8Array | undefined> {
    for (let attempt = 0; attempt < 2; attempt += 1) {
      throwIfAborted(signal);
      let opened: IDBDatabase | undefined;
      try {
        opened = await openDatabase(signal);
        const value = await touchArtifact(opened, key, signal);
        throwIfAborted(signal);
        return value;
      } catch (error) {
        if (signal?.aborted || isAbortError(error)) throw abortReason(signal, error);
        invalidateDatabase(opened);
      }
    }
    return undefined;
  }

  async put(key: string, artifact: Uint8Array | Blob, signal?: AbortSignal): Promise<void> {
    throwIfAborted(signal);
    if ((artifact instanceof Blob ? artifact.size : artifact.byteLength) > MAX_COMPILE_ARTIFACT_BYTES) return;
    let data: ArrayBuffer | Blob | undefined;
    for (let attempt = 0; attempt < 2; attempt += 1) {
      throwIfAborted(signal);
      let opened: IDBDatabase | undefined;
      try {
        opened = await openDatabase(signal);
        data ??= artifact instanceof Blob ? artifact
          : artifact.buffer instanceof ArrayBuffer && artifact.byteLength === artifact.buffer.byteLength
            ? artifact.buffer : artifact.slice().buffer;
        await writeArtifactWithQuotaRecovery(opened, key, data, signal);
        await trim(opened, key, signal);
        throwIfAborted(signal);
        return;
      } catch (error) {
        if (signal?.aborted || isAbortError(error)) throw abortReason(signal, error);
        invalidateDatabase(opened);
      }
    }
  }

  async delete(key: string, signal?: AbortSignal): Promise<void> {
    for (let attempt = 0; attempt < 2; attempt += 1) {
      throwIfAborted(signal);
      let opened: IDBDatabase | undefined;
      try {
        opened = await openDatabase(signal);
        await runIdbTransaction(
          opened,
          [STORE, META_STORE],
          "readwrite",
          (store, transaction) => {
            store.delete(key);
            transaction.objectStore(META_STORE).delete(metadataKey(key));
          },
          signal,
        );
        throwIfAborted(signal);
        return;
      } catch (error) {
        if (signal?.aborted || isAbortError(error)) throw abortReason(signal, error);
        invalidateDatabase(opened);
      }
    }
  }
}

interface CacheEntry {
  readonly key: string;
  readonly bytes: number;
  readonly lastUsed: number;
  readonly order: number;
}

interface CacheMetadata {
  readonly bytes: number;
  readonly lastUsed: number;
  readonly order: number;
}

function metadataKey(key: string): IDBValidKey {
  return ["entry", key];
}

function decodeProgramArtifact(value: unknown): ArrayBuffer | Blob | undefined {
  return value instanceof ArrayBuffer || value instanceof Blob ? value : undefined;
}

function decodeMetadata(value: unknown): CacheMetadata | undefined {
  if (!value || typeof value !== "object") return undefined;
  const candidate = value as { bytes?: unknown; lastUsed?: unknown; order?: unknown };
  if (typeof candidate.bytes !== "number" || !Number.isFinite(candidate.bytes)) return undefined;
  if (typeof candidate.lastUsed !== "number" || !Number.isFinite(candidate.lastUsed)) return undefined;
  if (typeof candidate.order !== "number" || !Number.isFinite(candidate.order)) return undefined;
  return {
    bytes: Math.max(0, candidate.bytes),
    lastUsed: candidate.lastUsed,
    order: candidate.order,
  };
}

function decodeCounter(value: unknown): number {
  if (!value || typeof value !== "object") return 0;
  const counter = (value as { value?: unknown }).value;
  return typeof counter === "number" && Number.isFinite(counter) ? Math.max(0, counter) : 0;
}

async function touchArtifact(
  database: IDBDatabase,
  key: string,
  signal?: AbortSignal,
): Promise<Uint8Array | undefined> {
  let artifact: ArrayBuffer | Blob | undefined;
  await runIdbTransaction(
    database,
    [STORE, META_STORE],
    "readwrite",
    (store, transaction, track) => {
      const metadata = transaction.objectStore(META_STORE);
      let programValue: unknown;
      let currentMetadata: CacheMetadata | undefined;
      let counter = 0;
      let ready = 0;
      const touch = (): void => {
        if (ready !== 3) return;
        const value = decodeProgramArtifact(programValue);
        if (!value) return;
        artifact = value;
        const order = Math.max(counter, currentMetadata?.order ?? 0) + 1;
        track(metadata.put({
          bytes: value instanceof Blob ? value.size : value.byteLength,
          lastUsed: Date.now(),
          order,
        }, metadataKey(key)));
        track(metadata.put({ value: order }, COUNTER_KEY));
      };
      const programRequest = store.get(key);
      const metadataRequest = metadata.get(metadataKey(key));
      const counterRequest = metadata.get(COUNTER_KEY);
      track(programRequest);
      track(metadataRequest);
      track(counterRequest);
      programRequest.onsuccess = () => {
        programValue = programRequest.result;
        ready += 1;
        touch();
      };
      metadataRequest.onsuccess = () => {
        currentMetadata = decodeMetadata(metadataRequest.result);
        ready += 1;
        touch();
      };
      counterRequest.onsuccess = () => {
        counter = decodeCounter(counterRequest.result);
        ready += 1;
        touch();
      };
    },
    signal,
  );
  if (!artifact) return undefined;
  if (artifact instanceof Blob) {
    const bytes = new Uint8Array(await abortableHostWait(artifact.arrayBuffer(), signal));
    artifactBlobs.set(bytes, artifact);
    return bytes;
  }
  return new Uint8Array(artifact);
}

function writeArtifact(
  database: IDBDatabase,
  key: string,
  artifact: ArrayBuffer | Blob,
  signal?: AbortSignal,
): Promise<void> {
  throwIfAborted(signal);
  return new Promise((resolve, reject) => {
    let transaction: IDBTransaction;
    try {
      transaction = database.transaction([STORE, META_STORE], "readwrite");
    } catch (error) {
      reject(error);
      return;
    }
    let pendingError: unknown;
    let settled = false;
    const finish = (error?: unknown): void => {
      if (settled) return;
      settled = true;
      signal?.removeEventListener("abort", abort);
      if (error === undefined) resolve();
      else reject(error);
    };
    const abort = (): void => {
      pendingError = abortReason(signal);
      try {
        transaction.abort();
      } catch {
        finish(pendingError);
      }
    };
    signal?.addEventListener("abort", abort, { once: true });
    transaction.oncomplete = () => finish();
    transaction.onerror = () => {
      pendingError ??= transaction.error ?? new Error("compile cache write failed");
    };
    transaction.onabort = () => finish(pendingError ?? transaction.error ?? new Error("compile cache write aborted"));
    try {
      const store = transaction.objectStore(STORE);
      const metadata = transaction.objectStore(META_STORE);
      const request = metadata.get(COUNTER_KEY);
      request.onerror = () => {
        pendingError = request.error ?? new Error("compile cache cursor failed");
        try {
          transaction.abort();
        } catch {
          finish(pendingError);
        }
      };
      request.onsuccess = () => {
        const order = decodeCounter(request.result) + 1;
        try {
          store.put(artifact, key);
          metadata.put({ bytes: artifact instanceof Blob ? artifact.size : artifact.byteLength, lastUsed: Date.now(), order }, metadataKey(key));
          metadata.put({ value: order }, COUNTER_KEY);
        } catch (error) {
          pendingError = error;
          try {
            transaction.abort();
          } catch {
            finish(pendingError);
          }
        }
      };
    } catch (error) {
      pendingError = error;
      try {
        transaction.abort();
      } catch {
        finish(pendingError);
      }
    }
  });
}

async function writeArtifactWithQuotaRecovery(
  database: IDBDatabase,
  key: string,
  artifact: ArrayBuffer | Blob,
  signal?: AbortSignal,
): Promise<void> {
  throwIfAborted(signal);
  try {
    await writeArtifact(database, key, artifact, signal);
    return;
  } catch (error) {
    throwIfAborted(signal);
    if (!isQuotaError(error)) throw error;
  }
  const removable = (await cacheEntries(database, signal))
    .filter((entry) => entry.key !== key)
    .sort(compareEntries);
  for (const entry of removable) {
    throwIfAborted(signal);
    await deleteKeys(database, [entry.key], signal);
    try {
      await writeArtifact(database, key, artifact, signal);
      return;
    } catch (error) {
      throwIfAborted(signal);
      if (!isQuotaError(error)) throw error;
      if (entry === removable.at(-1)) throw error;
    }
  }
  throw new DOMException("compile cache quota exceeded", "QuotaExceededError");
}

function cacheEntries(database: IDBDatabase, signal?: AbortSignal): Promise<CacheEntry[]> {
  let entries: CacheEntry[] = [];
  return runIdbTransaction(
    database,
    META_STORE,
    "readonly",
    (store, _transaction, track) => {
      const request = store.openCursor();
      track(request);
      request.onsuccess = () => {
        const cursor = request.result;
        if (cursor) {
          const key = decodeMetadataKey(cursor.primaryKey);
          const metadata = decodeMetadata(cursor.value);
          if (key !== undefined && metadata) entries.push({ key, ...metadata });
          cursor.continue();
        }
      };
      return undefined;
    },
    signal,
  ).then(() => entries);
}

async function trim(database: IDBDatabase, keep: string, signal?: AbortSignal): Promise<void> {
  await runIdbTransaction(
    database,
    [STORE, META_STORE],
    "readwrite",
    (programs, transaction, track) => {
      const store = transaction.objectStore(META_STORE);
      const entries: CacheEntry[] = [];
      const request = store.openCursor();
      track(request);
      request.onsuccess = () => {
        const cursor = request.result;
        if (cursor) {
          const key = decodeMetadataKey(cursor.primaryKey);
          const metadata = decodeMetadata(cursor.value);
          if (key !== undefined && metadata) entries.push({ key, ...metadata });
          cursor.continue();
          return;
        }
        const removable = entries
          .filter((entry) => entry.key !== keep)
          .sort(compareEntries);
        let bytes = entries.reduce((sum, entry) => sum + entry.bytes, 0);
        let count = entries.length;
        for (const entry of removable) {
          if (count <= MAX_ARTIFACTS && bytes <= MAX_COMPILE_CACHE_BYTES) break;
          track(programs.delete(entry.key));
          track(store.delete(metadataKey(entry.key)));
          bytes -= entry.bytes;
          count -= 1;
        }
      };
    },
    signal,
  );
}

function decodeMetadataKey(value: IDBValidKey): string | undefined {
  return Array.isArray(value)
    && value.length === 2
    && value[0] === "entry"
    && typeof value[1] === "string"
    ? value[1]
    : undefined;
}

function compareEntries(left: CacheEntry, right: CacheEntry): number {
  return left.order - right.order
    || left.lastUsed - right.lastUsed
    || String(left.key).localeCompare(String(right.key));
}

function deleteKeys(
  database: IDBDatabase,
  keys: readonly IDBValidKey[],
  signal?: AbortSignal,
): Promise<void> {
  if (!keys.length) return Promise.resolve();
  return runIdbTransaction(database, [STORE, META_STORE], "readwrite", (store, transaction) => {
    const metadata = transaction.objectStore(META_STORE);
    for (const key of keys) {
      store.delete(key);
      if (typeof key === "string") metadata.delete(metadataKey(key));
    }
  }, signal).then(() => undefined);
}

let database: Promise<IDBDatabase> | undefined;
let activeDatabase: IDBDatabase | undefined;

function openDatabase(signal?: AbortSignal): Promise<IDBDatabase> {
  return abortableHostWait(openSharedDatabase(), signal);
}

function openSharedDatabase(): Promise<IDBDatabase> {
  if (database) return database;
  const pending = openValidatedDatabase();
  database = pending;
  void pending.then(
    (opened) => {
      if (database !== pending) {
        opened.close();
        return;
      }
      activeDatabase = opened;
      opened.onversionchange = () => invalidateDatabase(opened);
    },
    () => {
      if (database === pending) database = undefined;
    },
  );
  return pending;
}

async function openValidatedDatabase(): Promise<IDBDatabase> {
  const opened = await openRawDatabase();
  if (validDatabaseSchema(opened)) return opened;
  opened.close();
  await deleteDatabase();
  const repaired = await openRawDatabase();
  if (validDatabaseSchema(repaired)) return repaired;
  repaired.close();
  throw new Error("compile cache schema repair failed");
}

function openRawDatabase(): Promise<IDBDatabase> {
  return openIdbDatabase(DATABASE, {
    version: VERSION,
    upgrade: ({ database, transaction }) => {
      if (database.objectStoreNames.contains(STORE)) {
        const store = transaction.objectStore(STORE);
        if (store.keyPath !== null || store.autoIncrement) {
          database.deleteObjectStore(STORE);
          database.createObjectStore(STORE);
        }
      } else database.createObjectStore(STORE);
      if (database.objectStoreNames.contains(META_STORE)) {
        const metadata = transaction.objectStore(META_STORE);
        if (metadata.keyPath !== null || metadata.autoIncrement) {
          database.deleteObjectStore(META_STORE);
          database.createObjectStore(META_STORE);
        }
      } else database.createObjectStore(META_STORE);
    },
  });
}

function validDatabaseSchema(opened: IDBDatabase): boolean {
  if (!opened.objectStoreNames.contains(STORE) || !opened.objectStoreNames.contains(META_STORE)) return false;
  try {
    const store = opened.transaction(STORE).objectStore(STORE);
    const metadata = opened.transaction(META_STORE).objectStore(META_STORE);
    return store.keyPath === null && !store.autoIncrement
      && metadata.keyPath === null && !metadata.autoIncrement;
  } catch {
    return false;
  }
}

function deleteDatabase(): Promise<void> {
  return deleteIdbDatabase(DATABASE);
}

function invalidateDatabase(opened?: IDBDatabase): void {
  if (opened && activeDatabase !== opened) return;
  activeDatabase?.close();
  activeDatabase = undefined;
  database = undefined;
}

function throwIfAborted(signal?: AbortSignal): void {
  if (!signal?.aborted) return;
  throw abortReason(signal);
}

function abortReason(signal: AbortSignal | undefined, fallback?: unknown): unknown {
  if (signal?.reason !== undefined) return signal.reason;
  if (fallback !== undefined && isAbortError(fallback)) return fallback;
  return new DOMException("The operation was aborted", "AbortError");
}

function isAbortError(error: unknown): boolean {
  return error instanceof DOMException
    ? error.name === "AbortError"
    : error instanceof Error && error.name === "AbortError";
}

function isQuotaError(error: unknown): boolean {
  return error instanceof DOMException
    ? error.name === "QuotaExceededError"
    : error instanceof Error && error.name === "QuotaExceededError";
}

function hex(bytes: Uint8Array): string {
  return [...bytes]
    .map((value) => value.toString(16).padStart(2, "0"))
    .join("");
}
