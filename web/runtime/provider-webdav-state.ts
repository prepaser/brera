import { withLocalIdbLock } from "./provider-locks.js";
import { openIdbDatabase, runIdbTransaction } from "./idb.js";
import { abortableHostWait } from "./runtime-helpers.js";
import type { LocalIdentityLockManager, WebDavCleanupRecord } from "./provider-types.js";
import { MAX_SAVE_FILE_BYTES } from "./provider-policy.js";

const WEBDAV_CLEANUP_DATABASE = "brera-webdav-cleanups";
const WEBDAV_CLEANUP_STORE = "entries";
export const CLEANUP_REQUEST_TIMEOUT_MS = 500;
export const CLEANUP_RETRY_BASE_MS = 250;
export const CLEANUP_RETRY_MAX_MS = 10_000;
export const CLEANUP_RETRY_LIMIT = 6;
export const TEMPORARY_CLEANUP_LEASE_MS = 5 * 60 * 1000;
export const TEMPORARY_CLEANUP_LEASE_RENEW_MS = 60 * 1000;
export const MAX_WEBDAV_CLEANUP_RECORDS = 16;
export const MAX_WEBDAV_OWNED_WRITES = 16;
export const MAX_WEBDAV_OWNED_WRITE_BYTES = MAX_SAVE_FILE_BYTES;

export const volatileWebDavCleanups = new Map<string, WebDavCleanupRecord>();
export const activeWebDavTemporaryCleanups = new Map<string, string>();
const webDavMutationTails = new Map<string, Promise<void>>();

export function withWebDavMutationLock<T>(
  identity: string,
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  const name = `brera-webdav-atomic:${identity}`;
  const locks = (globalThis.navigator as Navigator & { locks?: LocalIdentityLockManager }).locks;
  if (locks) {
    return locks.request<T>(
      name,
      { mode: "exclusive", ...(signal ? { signal } : {}) },
      () => operation(async () => signal?.throwIfAborted()),
    );
  }
  const tail = webDavMutationTails.get(name) ?? Promise.resolve();
  const result = abortableHostWait(tail, signal)
    .then(() => withLocalIdbLock(name, operation, signal));
  const settled = result.then(() => undefined, () => undefined);
  const ordered = tail.then(() => settled);
  webDavMutationTails.set(name, ordered);
  void ordered.then(() => {
    if (webDavMutationTails.get(name) === ordered) webDavMutationTails.delete(name);
  });
  return result;
}

export function webDavCleanupKey(provider: string, path: string): string {
  return `${provider}\0${path}`;
}

interface WebDavCleanupLoad {
  readonly entries: readonly WebDavCleanupRecord[];
  readonly durable: boolean;
}

interface WebDavCleanupSave {
  readonly entry: WebDavCleanupRecord;
  readonly durable: boolean;
  readonly accepted: boolean;
}

let lastWebDavCleanupUpdate = 0;

function webDavCleanupNow(): number {
  const clock = globalThis.performance;
  return clock && Number.isFinite(clock.timeOrigin)
    ? Math.floor((clock.timeOrigin + clock.now()) * 1_000)
    : Date.now() * 1_000;
}

function updatedWebDavCleanup(entry: WebDavCleanupRecord, previous: number): WebDavCleanupRecord {
  const updatedAt = Math.min(
    Number.MAX_SAFE_INTEGER,
    Math.max(webDavCleanupNow(), lastWebDavCleanupUpdate + 1, previous + 1),
  );
  lastWebDavCleanupUpdate = updatedAt;
  return { ...entry, updatedAt };
}

export async function loadWebDavCleanups(provider: string): Promise<WebDavCleanupLoad> {
  try {
    const database = await openWebDavCleanupDatabase();
    try {
      const entries = await webDavCleanupTransaction<WebDavCleanupRecord[]>(
        database,
        "readonly",
        (store) => store.index("provider").getAll(provider, MAX_WEBDAV_CLEANUP_RECORDS + 1),
      );
      const merged = new Map(
        entries
          .filter((entry) => validWebDavCleanup(entry, provider))
          .map((entry) => [entry.key, entry] as const),
      );
      for (const entry of volatileWebDavCleanups.values()) {
        if (!validWebDavCleanup(entry, provider)) continue;
        const durable = merged.get(entry.key);
        if (!durable || (entry.updatedAt ?? 0) > (durable.updatedAt ?? 0)) {
          merged.set(entry.key, entry);
        }
      }
      const result = [...merged.values()];
      return { entries: result, durable: true };
    } finally {
      database.close();
    }
  } catch {
    return {
      entries: [...volatileWebDavCleanups.values()].filter((entry) =>
        validWebDavCleanup(entry, provider),
      ),
      durable: false,
    };
  }
}

export async function saveWebDavCleanup(entry: WebDavCleanupRecord): Promise<WebDavCleanupSave> {
  const previousVersion = entry.updatedAt ?? 0;
  entry = updatedWebDavCleanup(entry, previousVersion);
  const previousVolatile = volatileWebDavCleanups.get(entry.key);
  try {
    const database = await openWebDavCleanupDatabase();
    try {
      const saved = await putWebDavCleanup(database, entry, previousVersion);
      if (volatileWebDavCleanups.get(entry.key) === previousVolatile) {
        volatileWebDavCleanups.delete(entry.key);
      }
      return { entry: saved, durable: true, accepted: saved === entry };
    } finally {
      database.close();
    }
  } catch {
    volatileWebDavCleanups.set(entry.key, entry);
    return { entry, durable: false, accepted: true };
  }
}

function putWebDavCleanup(
  database: IDBDatabase,
  entry: WebDavCleanupRecord,
  previousVersion: number,
): Promise<WebDavCleanupRecord> {
  return new Promise((resolve, reject) => {
    const transaction = database.transaction(WEBDAV_CLEANUP_STORE, "readwrite");
    const store = transaction.objectStore(WEBDAV_CLEANUP_STORE);
    let failed = false;
    let saved = entry;
    const fail = (error: Error): void => {
      if (failed) return;
      failed = true;
      try { transaction.abort(); } catch {}
      reject(error);
    };
    const put = (): void => {
      const request = store.put(entry);
      request.onerror = () => fail(request.error ?? new Error("WebDAV cleanup request failed"));
    };
    const current = store.get(entry.key);
    current.onerror = () => fail(current.error ?? new Error("WebDAV cleanup request failed"));
    current.onsuccess = () => {
      if (validWebDavCleanup(current.result, entry.provider)) {
        if ((current.result.updatedAt ?? 0) > previousVersion) {
          saved = current.result;
          return;
        }
        put();
        return;
      }
      const entries = store.index("provider").getAll(entry.provider, MAX_WEBDAV_CLEANUP_RECORDS);
      entries.onerror = () => fail(entries.error ?? new Error("WebDAV cleanup request failed"));
      entries.onsuccess = () => {
        if (entries.result.length >= MAX_WEBDAV_CLEANUP_RECORDS) {
          fail(new Error(`WebDAV cleanup exceeds ${MAX_WEBDAV_CLEANUP_RECORDS} records`));
          return;
        }
        put();
      };
    };
    transaction.oncomplete = () => { if (!failed) resolve(saved); };
    transaction.onerror = () => fail(transaction.error ?? new Error("WebDAV cleanup transaction failed"));
    transaction.onabort = () => fail(transaction.error ?? new Error("WebDAV cleanup transaction aborted"));
  });
}

function newerWebDavCleanup(
  left: WebDavCleanupRecord | null,
  right: WebDavCleanupRecord | null,
): WebDavCleanupRecord | null {
  if (!left) return right;
  if (!right) return left;
  return (left.updatedAt ?? 0) >= (right.updatedAt ?? 0) ? left : right;
}

function deleteWebDavCleanup(
  database: IDBDatabase,
  entry: WebDavCleanupRecord,
): Promise<WebDavCleanupRecord | null> {
  return new Promise((resolve, reject) => {
    const transaction = database.transaction(WEBDAV_CLEANUP_STORE, "readwrite");
    const store = transaction.objectStore(WEBDAV_CLEANUP_STORE);
    let retained: WebDavCleanupRecord | null = null;
    const current = store.get(entry.key);
    current.onerror = () => reject(current.error ?? new Error("WebDAV cleanup request failed"));
    current.onsuccess = () => {
      if (
        validWebDavCleanup(current.result, entry.provider)
        && (current.result.updatedAt ?? 0) > (entry.updatedAt ?? 0)
      ) {
        retained = current.result;
        return;
      }
      const deletion = store.delete(entry.key);
      deletion.onerror = () => reject(deletion.error ?? new Error("WebDAV cleanup request failed"));
    };
    transaction.oncomplete = () => resolve(retained);
    transaction.onerror = () => reject(transaction.error ?? new Error("WebDAV cleanup transaction failed"));
    transaction.onabort = () => reject(transaction.error ?? new Error("WebDAV cleanup transaction aborted"));
  });
}

export async function removeWebDavCleanup(
  entry: WebDavCleanupRecord,
): Promise<WebDavCleanupRecord | null> {
  const volatile = volatileWebDavCleanups.get(entry.key);
  const retainedVolatile = volatile
    && validWebDavCleanup(volatile, entry.provider)
    && (volatile.updatedAt ?? 0) > (entry.updatedAt ?? 0)
    ? volatile
    : null;
  if (!retainedVolatile) volatileWebDavCleanups.delete(entry.key);
  try {
    const database = await openWebDavCleanupDatabase();
    try {
      const retained = newerWebDavCleanup(
        retainedVolatile,
        await deleteWebDavCleanup(database, entry),
      );
      return retained;
    } finally {
      database.close();
    }
  } catch {
    // A stale record is revalidated before any future deletion.
    return retainedVolatile;
  }
}

function validWebDavCleanup(
  entry: unknown,
  provider: string,
): entry is WebDavCleanupRecord {
  if (!entry || typeof entry !== "object") return false;
  const value = entry as Partial<WebDavCleanupRecord>;
  return (
    value.provider === provider &&
    typeof value.key === "string" &&
    typeof value.path === "string" &&
    typeof value.target === "string" &&
    typeof value.etag === "string" &&
    typeof value.digest === "string" &&
    typeof value.desiredDigest === "string" &&
    (value.updatedAt === undefined ||
      (typeof value.updatedAt === "number" && Number.isSafeInteger(value.updatedAt) && value.updatedAt >= 0)) &&
    (value.owner === undefined || typeof value.owner === "string") &&
    (value.leaseUntil === undefined || typeof value.leaseUntil === "number") &&
    (value.phase === "temporary" || value.phase === "prepared" || value.phase === "committed" || value.phase === "restored" || value.phase === "ambiguous") &&
    value.key === webDavCleanupKey(provider, value.path)
  );
}

function openWebDavCleanupDatabase(): Promise<IDBDatabase> {
  return openIdbDatabase(WEBDAV_CLEANUP_DATABASE, {
    version: 1,
    upgrade: ({ database, transaction }) => {
      if (!database.objectStoreNames.contains(WEBDAV_CLEANUP_STORE)) {
        database.createObjectStore(WEBDAV_CLEANUP_STORE, { keyPath: "key" });
      }
      const store = transaction?.objectStore(WEBDAV_CLEANUP_STORE);
      if (!store) return;
      if (!store.indexNames.contains("provider")) store.createIndex("provider", "provider");
    },
  }).catch((error) => {
    if (error instanceof Error && error.message.includes("is blocked")) {
      throw new Error("WebDAV cleanup database is blocked", { cause: error });
    }
    throw error;
  });
}

function webDavCleanupTransaction<T>(
  database: IDBDatabase,
  mode: IDBTransactionMode,
  operation: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  return runIdbTransaction(database, WEBDAV_CLEANUP_STORE, mode, operation).then((result) => result as T);
}
