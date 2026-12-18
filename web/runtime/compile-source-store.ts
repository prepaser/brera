import {
  IdbError,
  openIdbDatabase,
  runIdbTransaction,
  type IdbOpenOptions,
} from "./idb.js";
import {
  COMPILE_SOURCE_CHUNK_BYTES,
  MAX_COMPILE_SOURCE_BYTES,
  decodeSourceChunk,
  hashSourceChunk,
  sourceChunk,
  type CompileSourceChunk,
  type CompileSourceRequest,
} from "./compile-source-transfer.js";
import { createEphemeralCompileSourceSession } from "./compile-source-blob.js";
import { abortableHostWait, linkAbortSignals } from "./runtime-helpers.js";

export const COMPILE_SOURCE_STORE_DATABASE = "brera-compile-sources";
export const COMPILE_SOURCE_STORE_VERSION = 1;
export const COMPILE_SOURCE_MEMORY_LIMIT = 64 * 1024 * 1024;
const PERSIST_BATCH_BYTES = COMPILE_SOURCE_CHUNK_BYTES;
const PERSIST_BATCH_RECORDS = 128;
const READ_AHEAD_SOURCES = 32;
const READ_AHEAD_CONCURRENCY = 8;
const CLEANUP_WAIT_MS = 30_000;

const SESSION_STORE = "sessions";
const SOURCE_STORE = "sources";
const CHUNK_STORE = "chunks";

export interface CompileSourceSession {
  readonly id: string;
  readonly length: number;
  readonly persistent: boolean;
  read(index: number, signal?: AbortSignal): Promise<string>;
  readChunk(index: number, offset: number, signal?: AbortSignal): Promise<CompileSourceChunk & { readonly checksum: string }>;
  readAhead(index: number, signal?: AbortSignal): Promise<readonly (CompileSourceChunk & { readonly checksum: string })[]>;
  delete(): Promise<void>;
  close(): Promise<void>;
}

interface SessionRecord {
  readonly id: string;
  readonly managed?: true;
  readonly length: number;
  readonly totalBytes: number;
  readonly createdAt: number;
}

interface SessionLock {
  release(): void;
}

let orphanGc: Promise<void> | null = null;

interface SourceRecord {
  readonly key: string;
  readonly session: string;
  readonly index: number;
  readonly codeUnits: number;
  readonly bytes: number;
  readonly hash: string;
  readonly chunkCount: number;
}

interface ChunkRecord {
  readonly key: string;
  readonly session: string;
  readonly index: number;
  readonly offset: number;
  readonly data: ArrayBuffer;
  readonly checksum: string;
}

export async function createCompileSourceSession(
  sources: readonly string[],
  options: { readonly signal?: AbortSignal; readonly preferMemory?: boolean } = {},
): Promise<CompileSourceSession> {
  const { snapshot, bytes } = snapshotCompileSources(sources, options.signal);
  const id = createSessionId();
  if (options.preferMemory && bytes <= COMPILE_SOURCE_MEMORY_LIMIT) {
    return createMemorySession(snapshot, options.signal, id);
  }
  if (!hasNavigatorLocks()) {
    if (typeof indexedDB === "undefined") return createFallbackSession(id, snapshot, bytes, options.signal);
    return createEphemeralCompileSourceSession(id, snapshot, options.signal);
  }
  let database: IDBDatabase;
  try {
    database = await openCompileSourceDatabase(options.signal);
  } catch (error) {
    options.signal?.throwIfAborted();
    if (error instanceof Error && error.name === "AbortError") throw error;
    return createFallbackSession(id, snapshot, bytes, options.signal);
  }
  if (hasNavigatorLocks()) {
    const currentGc = orphanGc ??= startOrphanGc();
    currentGc.then(() => {
      if (orphanGc === currentGc) orphanGc = null;
    });
    try {
      await waitForOrphanGc(currentGc, options.signal);
    } catch (error) {
      database.close();
      throw error;
    }
  }
  let lock: SessionLock | null;
  try {
    lock = await acquireSessionLock(id, options.signal);
  } catch (error) {
    database.close();
    options.signal?.throwIfAborted();
    if (error instanceof Error && error.name === "AbortError") throw error;
    if (bytes > COMPILE_SOURCE_MEMORY_LIMIT) return createEphemeralCompileSourceSession(id, snapshot, options.signal);
    throw error;
  }
  try {
    const metadata = await putPersistentSession(database, id, snapshot, options.signal, Boolean(lock));
    return new PersistentCompileSourceSession(id, snapshot.length, database, lock, metadata);
  } catch (error) {
    const cleanup = deletePersistentSession(database, id).catch(() => undefined).finally(() => {
      lock?.release();
      database.close();
    });
    const controller = new AbortController();
    const linked = linkAbortSignals(controller.signal, options.signal);
    const timer = setTimeout(() => controller.abort(), CLEANUP_WAIT_MS);
    try {
      await abortableHostWait(cleanup, linked.signal).catch(() => undefined);
    } finally {
      clearTimeout(timer);
      linked.cleanup();
    }
    options.signal?.throwIfAborted();
    if (error instanceof Error && error.name === "AbortError") throw error;
    if (!isQuotaError(error) && !(bytes > COMPILE_SOURCE_MEMORY_LIMIT && isStorageUnavailable(error))) throw error;
    return createFallbackSession(id, snapshot, bytes, options.signal);
  }
}

function createFallbackSession(id: string, sources: readonly string[], bytes: number, signal?: AbortSignal): Promise<CompileSourceSession> | CompileSourceSession {
  return bytes <= COMPILE_SOURCE_MEMORY_LIMIT
    ? createMemorySession(sources, signal, id)
    : createEphemeralCompileSourceSession(id, sources, signal);
}

export function createReferencedCompileSourceSession(
  sources: readonly string[],
  signal?: AbortSignal,
): CompileSourceSession {
  const { snapshot } = snapshotCompileSources(sources, signal);
  return new MemoryCompileSourceSession(createSessionId(), snapshot);
}

class MemoryCompileSourceSession implements CompileSourceSession {
  readonly persistent = false;
  #sources: readonly string[] | null;
  readonly #length: number;
  #closed = false;

  constructor(
    readonly id: string,
    sources: readonly string[],
  ) {
    this.#sources = sources;
    this.#length = sources.length;
  }

  get length(): number {
    return this.#length;
  }

  async read(index: number, signal?: AbortSignal): Promise<string> {
    signal?.throwIfAborted();
    if (this.#closed) throw new Error("compile source session is closed");
    const sources = this.#sources!;
    if (!Number.isInteger(index) || index < 0 || index >= sources.length) {
      throw new RangeError(`compile source index ${index} is out of range`);
    }
    return sources[index]!;
  }

  async readChunk(index: number, offset: number, signal?: AbortSignal): Promise<CompileSourceChunk & { readonly checksum: string }> {
    const source = await this.read(index, signal);
    signal?.throwIfAborted();
    const request = sourceRequest(index, offset);
    const chunk = sourceChunk(source, request);
    const checksum = await hashSourceChunk(chunk.data);
    signal?.throwIfAborted();
    if (this.#closed) throw new Error("compile source session is closed");
    return { ...chunk, checksum };
  }

  async readAhead(index: number, signal?: AbortSignal): Promise<readonly (CompileSourceChunk & { readonly checksum: string })[]> {
    if (!Number.isInteger(index) || index < 0 || index >= this.length) throw new RangeError(`compile source index ${index} is out of range`);
    const result: (CompileSourceChunk & { readonly checksum: string })[] = [];
    let bytes = 0;
    for (let sourceIndex = index; sourceIndex < Math.min(this.length, index + READ_AHEAD_SOURCES); sourceIndex += 1) {
      signal?.throwIfAborted();
      const source = this.#sources?.[sourceIndex];
      if (source === undefined) throw new Error(`compile source ${sourceIndex} is missing`);
      const nextBytes = Math.min(PERSIST_BATCH_BYTES, source.length * 2);
      if (result.length && bytes + nextBytes > PERSIST_BATCH_BYTES) break;
      const chunk = await this.readChunk(sourceIndex, 0, signal);
      signal?.throwIfAborted();
      result.push(chunk);
      bytes += chunk.data.byteLength;
      if (bytes >= PERSIST_BATCH_BYTES) break;
    }
    return result;
  }

  async delete(): Promise<void> {
    this.#closed = true;
    this.#sources = null;
  }

  async close(): Promise<void> {
    this.#closed = true;
    this.#sources = null;
  }
}

class PersistentCompileSourceSession implements CompileSourceSession {
  readonly persistent = true;
  readonly #database: IDBDatabase;
  readonly #lock: SessionLock | null;
  readonly #metadata: readonly SourceRecord[];
  #closed = false;

  constructor(
    readonly id: string,
    readonly length: number,
    database: IDBDatabase,
    lock: SessionLock | null,
    metadata: readonly SourceRecord[],
  ) {
    this.#database = database;
    this.#lock = lock;
    this.#metadata = metadata;
  }

  async read(index: number, signal?: AbortSignal): Promise<string> {
    signal?.throwIfAborted();
    this.assertOpen();
    if (!Number.isInteger(index) || index < 0 || index >= this.length) {
      throw new RangeError(`compile source index ${index} is out of range`);
    }
    const source = this.#metadata[index];
    if (!source) throw new Error(`compile source ${index} is missing`);
    const values: string[] = [];
    const checksums: string[] = [];
    for (let offset = 0; offset < source.bytes || offset === 0 && source.bytes === 0; offset += COMPILE_SOURCE_CHUNK_BYTES) {
      const chunk = await this.readChunk(index, offset, signal);
      values.push(decodeSourceChunk(chunk, sourceRequest(index, offset)).text);
      checksums.push(chunk.checksum);
      if (source.bytes === 0) break;
    }
    signal?.throwIfAborted();
    const result = values.join("");
    if (result.length !== source.codeUnits || checksums.join("") !== source.hash) throw new Error(`compile source ${index} is corrupt`);
    return result;
  }

  async readChunk(index: number, offset: number, signal?: AbortSignal): Promise<CompileSourceChunk & { readonly checksum: string }> {
    this.assertOpen();
    signal?.throwIfAborted();
    if (!Number.isInteger(index) || index < 0 || index >= this.length) throw new RangeError(`compile source index ${index} is out of range`);
    if (!Number.isInteger(offset) || offset < 0 || offset % COMPILE_SOURCE_CHUNK_BYTES !== 0) {
      throw new RangeError(`compile source offset ${offset} is invalid`);
    }
    const request = sourceRequest(index, offset);
    const source = this.#metadata[index];
    if (!source || offset >= source.bytes && source.bytes !== 0) throw new Error(`compile source ${index} is missing`);
    const chunk = await runIdbTransaction<ChunkRecord>(
      this.#database,
      CHUNK_STORE,
      "readonly",
      (store, _transaction, track) => track(store.get(chunkKey(this.id, index, offset))),
      signal,
    );
    if (!chunk) throw new Error(`compile source ${index} chunk is missing`);
    const chunkNumber = offset / COMPILE_SOURCE_CHUNK_BYTES;
    const expectedChecksum = source.hash.slice(chunkNumber * 64, (chunkNumber + 1) * 64);
    if (chunkNumber >= source.chunkCount || chunk.checksum !== expectedChecksum) {
      throw new Error(`compile source ${index} chunk checksum mismatch`);
    }
    const expectedBytes = Math.min(COMPILE_SOURCE_CHUNK_BYTES, source.bytes - offset);
    if (expectedBytes < 0 || chunk.data.byteLength !== expectedBytes || chunk.data.byteLength % 2 !== 0) {
      throw new Error(`compile source ${index} chunk length mismatch`);
    }
    const value = {
      ...request,
      type: "compileSourceChunk" as const,
      codeUnits: source.codeUnits,
      data: chunk.data,
    } satisfies CompileSourceChunk;
    if (await hashSourceChunk(chunk.data) !== chunk.checksum) throw new Error(`compile source ${index} chunk is corrupt`);
    signal?.throwIfAborted();
    this.assertOpen();
    return { ...value, checksum: chunk.checksum };
  }

  async readAhead(index: number, signal?: AbortSignal): Promise<readonly (CompileSourceChunk & { readonly checksum: string })[]> {
    this.assertOpen();
    if (!Number.isInteger(index) || index < 0 || index >= this.length) throw new RangeError(`compile source index ${index} is out of range`);
    const selected: number[] = [];
    let bytes = 0;
    for (let sourceIndex = index; sourceIndex < Math.min(this.length, index + READ_AHEAD_SOURCES); sourceIndex += 1) {
      const size = Math.min(PERSIST_BATCH_BYTES, this.#metadata[sourceIndex]?.bytes ?? 0);
      if (selected.length && bytes + size > PERSIST_BATCH_BYTES) break;
      selected.push(sourceIndex);
      bytes += size;
      if (bytes >= PERSIST_BATCH_BYTES) break;
    }
    const result = new Array<CompileSourceChunk & { readonly checksum: string }>(selected.length);
    let next = 0;
    const worker = async (): Promise<void> => {
      while (true) {
        signal?.throwIfAborted();
        const slot = next++;
        if (slot >= selected.length) return;
        result[slot] = await this.readChunk(selected[slot]!, 0, signal);
      }
    };
    await Promise.all(Array.from({ length: Math.min(READ_AHEAD_CONCURRENCY, Math.max(1, selected.length)) }, () => worker()));
    return result;
  }

  async delete(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    try {
      await deletePersistentSession(this.#database, this.id);
    } finally {
      this.#lock?.release();
      this.#database.close();
    }
  }

  async close(): Promise<void> {
    if (this.#closed) return;
    this.#closed = true;
    try {
      this.#lock?.release();
    } finally {
      this.#database.close();
    }
  }

  private assertOpen(): void {
    if (this.#closed) throw new Error("compile source session is closed");
  }
}

function createMemorySession(
  sources: readonly string[],
  signal: AbortSignal | undefined,
  id: string,
): CompileSourceSession {
  let totalBytes = 0;
  for (const source of sources) {
    signal?.throwIfAborted();
    totalBytes += source.length * 2;
    if (totalBytes > COMPILE_SOURCE_MEMORY_LIMIT) throw sourceQuotaError();
  }
  return new MemoryCompileSourceSession(id, sources);
}

function snapshotCompileSources(
  sources: readonly string[],
  signal?: AbortSignal,
): { readonly snapshot: readonly string[]; readonly bytes: number } {
  signal?.throwIfAborted();
  const snapshot = [...sources];
  let bytes = 0;
  for (const source of snapshot) {
    signal?.throwIfAborted();
    if (typeof source !== "string") throw new Error("compile sources must be strings");
    bytes += source.length * 2;
    if (bytes > MAX_COMPILE_SOURCE_BYTES) throw new Error("compile sources exceed byte limit");
  }
  return { snapshot, bytes };
}

async function openCompileSourceDatabase(signal?: AbortSignal): Promise<IDBDatabase> {
  const options: IdbOpenOptions = {
    version: COMPILE_SOURCE_STORE_VERSION,
    upgrade: ({ database }) => {
      if (!database.objectStoreNames.contains(SESSION_STORE)) database.createObjectStore(SESSION_STORE, { keyPath: "id" });
      if (!database.objectStoreNames.contains(SOURCE_STORE)) database.createObjectStore(SOURCE_STORE, { keyPath: "key" });
      if (!database.objectStoreNames.contains(CHUNK_STORE)) database.createObjectStore(CHUNK_STORE, { keyPath: "key" });
    },
    ...(signal ? { signal } : {}),
  };
  return openIdbDatabase(COMPILE_SOURCE_STORE_DATABASE, options);
}

async function putPersistentSession(
  database: IDBDatabase,
  id: string,
  sources: readonly string[],
  signal?: AbortSignal,
  managed = false,
): Promise<readonly SourceRecord[]> {
  let totalBytes = 0;
  const metadata: SourceRecord[] = [];
  const batch: { readonly store: typeof SOURCE_STORE | typeof CHUNK_STORE; readonly value: SourceRecord | ChunkRecord }[] = [];
  let batchBytes = 0;
  const flush = async (): Promise<void> => {
    if (!batch.length) return;
    const pending = batch.splice(0, batch.length);
    batchBytes = 0;
    await runIdbTransaction(database, [SOURCE_STORE, CHUNK_STORE], "readwrite", (store) => {
      const requests: IDBRequest<unknown>[] = [];
      for (const item of pending) {
        const request = store.transaction.objectStore(item.store).put(item.value);
        requests.push(request as unknown as IDBRequest<unknown>);
      }
      return requests;
    }, signal);
  };
  const session: SessionRecord = {
    id,
    length: sources.length,
    totalBytes: 0,
    createdAt: Date.now(),
    ...(managed ? { managed: true as const } : {}),
  };
  await runIdbTransaction(database, SESSION_STORE, "readwrite", (store) =>
    store.put(session) as unknown as IDBRequest<unknown>, signal);
  for (let index = 0; index < sources.length; index += 1) {
    signal?.throwIfAborted();
    const source = sources[index]!;
    if (source.length * 2 > MAX_COMPILE_SOURCE_BYTES) throw sourceQuotaError();
    const chunkCount = Math.max(1, Math.ceil(source.length * 2 / COMPILE_SOURCE_CHUNK_BYTES));
    const checksums: string[] = [];
    for (let chunk = 0; chunk < chunkCount; chunk += 1) {
      const offset = chunk * COMPILE_SOURCE_CHUNK_BYTES;
      const value = sourceChunk(source, sourceRequest(index, offset));
      const record: ChunkRecord = {
        key: chunkKey(id, index, offset),
        session: id,
        index,
        offset,
        data: value.data,
        checksum: await hashSourceChunk(value.data),
      };
      checksums.push(record.checksum);
      if (batch.length >= PERSIST_BATCH_RECORDS || batchBytes + record.data.byteLength > PERSIST_BATCH_BYTES && batch.length) await flush();
      batch.push({ store: CHUNK_STORE, value: record });
      batchBytes += record.data.byteLength;
    }
    totalBytes += source.length * 2;
    const sourceRecord = {
      key: sourceKey(id, index),
      session: id,
      index,
      codeUnits: source.length,
      bytes: source.length * 2,
      hash: checksums.join(""),
      chunkCount,
    } satisfies SourceRecord;
    if (batch.length >= PERSIST_BATCH_RECORDS) await flush();
    batch.push({ store: SOURCE_STORE, value: sourceRecord });
    metadata.push(sourceRecord);
  }
  await flush();
  await runIdbTransaction(database, SESSION_STORE, "readwrite", (store) =>
    store.put({ ...session, totalBytes }) as unknown as IDBRequest<unknown>, signal);
  return metadata;
}

async function deletePersistentSession(database: IDBDatabase, id: string): Promise<void> {
  const prefix = `${id}\0`;
  for (const storeName of [CHUNK_STORE, SOURCE_STORE]) {
    await runIdbTransaction(database, storeName, "readwrite", (store, _transaction, track) => {
      const keys = track(store.getAllKeys(IDBKeyRange.bound(prefix, `${prefix}\uffff`)));
      keys.onsuccess = () => {
        for (const key of keys.result) track(store.delete(key));
      };
      return keys;
    });
  }
  await runIdbTransaction(database, SESSION_STORE, "readwrite", (store) => store.delete(id));
}

function hasNavigatorLocks(): boolean {
  return typeof navigator !== "undefined" && Boolean(navigator.locks);
}

async function startOrphanGc(): Promise<void> {
  let database: IDBDatabase | undefined;
  try {
    database = await openCompileSourceDatabase();
    await cleanupOrphanSessions(database);
  } catch {
    return;
  } finally {
    database?.close();
  }
}

async function waitForOrphanGc(gc: Promise<void>, signal?: AbortSignal): Promise<void> {
  if (!signal) {
    await gc;
    return;
  }
  signal.throwIfAborted();
  let abort!: () => void;
  const cancelled = new Promise<never>((_resolve, reject) => {
    abort = () => {
      try {
        signal.throwIfAborted();
      } catch (error) {
        reject(error);
        return;
      }
      reject(new DOMException("The operation was aborted", "AbortError"));
    };
    signal.addEventListener("abort", abort, { once: true });
  });
  try {
    await Promise.race([gc, cancelled]);
  } finally {
    signal.removeEventListener("abort", abort);
  }
}

async function acquireSessionLock(id: string, signal?: AbortSignal): Promise<SessionLock | null> {
  const locks = typeof navigator !== "undefined" ? navigator.locks : undefined;
  if (!locks) return null;
  let release!: () => void;
  let resolveAcquired!: (value: boolean) => void;
  const acquired = new Promise<boolean>((resolve) => { resolveAcquired = resolve; });
  const held = new Promise<void>((resolve) => { release = resolve; });
  const request = locks.request(
    `brera-compile-source/${id}`,
    { mode: "exclusive", ...(signal ? { signal } : {}) },
    async (lock) => {
      if (!lock) {
        resolveAcquired(false);
        return false;
      }
      resolveAcquired(true);
      await held;
      return true;
    },
  );
  void request.catch(() => resolveAcquired(false));
  if (!await acquired) {
    await request.catch(() => undefined);
    signal?.throwIfAborted();
    throw new Error(`compile source session lock is unavailable: ${id}`);
  }
  return { release };
}

async function cleanupOrphanSessions(database: IDBDatabase): Promise<void> {
  const sessions = await runIdbTransaction<SessionRecord[]>(
    database,
    SESSION_STORE,
    "readonly",
    (store, _transaction, track) => track(store.getAll()),
  );
  for (const session of sessions ?? []) {
    if (!session.managed || typeof session.id !== "string") continue;
    const lock = await tryAcquireAvailableSessionLock(session.id);
    if (!lock) continue;
    try {
      await deletePersistentSession(database, session.id);
    } finally {
      lock.release();
    }
  }
}

async function tryAcquireAvailableSessionLock(id: string): Promise<SessionLock | null> {
  const locks = typeof navigator !== "undefined" ? navigator.locks : undefined;
  if (!locks) return null;
  let release!: () => void;
  let resolveAcquired!: (value: boolean) => void;
  const acquired = new Promise<boolean>((resolve) => { resolveAcquired = resolve; });
  const held = new Promise<void>((resolve) => { release = resolve; });
  const request = locks.request(
    `brera-compile-source/${id}`,
    { mode: "exclusive", ifAvailable: true },
    async (lock) => {
      if (!lock) {
        resolveAcquired(false);
        return false;
      }
      resolveAcquired(true);
      await held;
      return true;
    },
  );
  void request.catch(() => resolveAcquired(false));
  return await acquired ? { release } : null;
}

function sourceKey(session: string, index: number): string {
  return `${session}\0source\0${index}`;
}

function chunkKey(session: string, index: number, chunk: number): string {
  return `${session}\0chunk\0${index}\0${chunk}`;
}

function sourceRequest(index: number, offset: number): CompileSourceRequest {
  return { type: "compileSourceRequest", id: 1, index, offset };
}

function createSessionId(): string {
  return typeof crypto.randomUUID === "function"
    ? crypto.randomUUID()
    : `${Date.now().toString(36)}-${Math.random().toString(36).slice(2)}`;
}

function isQuotaError(error: unknown): boolean {
  return error instanceof DOMException && error.name === "QuotaExceededError" ||
    error instanceof Error && /quota|storage/i.test(error.message);
}

function isStorageUnavailable(error: unknown): boolean {
  return error instanceof IdbError || error instanceof DOMException &&
    ["SecurityError", "NotAllowedError", "InvalidStateError", "UnknownError"].includes(error.name);
}

function sourceQuotaError(): Error {
  const error = new Error(`compile sources exceed ${COMPILE_SOURCE_MEMORY_LIMIT} bytes`);
  error.name = "QuotaExceededError";
  return error;
}
