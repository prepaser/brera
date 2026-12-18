import {
  caseFoldPath,
  normalizePath,
} from "./provider-paths.js";
import type {
  LocalIdentityLockManager,
  LocalIdentityRecord,
  LocalLockRecord,
} from "./provider-types.js";
import { openIdbDatabase } from "./idb.js";

const LOCAL_IDENTITY_DATABASE = "brera-local-identities";
const LOCAL_IDENTITY_STORE = "directories";
const LOCAL_LOCK_DATABASE = "brera-local-locks";
const LOCAL_LOCK_STORE = "locks";
const LOCAL_LOCK_LEASE_MS = 5 * 60 * 1000;
const LOCAL_LOCK_RETRY_MS = 25;
const LOCAL_PHYSICAL_GATE = "brera-local-physical-gate";
const LOCAL_PHYSICAL_REGISTRY = "brera-local-physical-registry";
const LOCAL_PARENT_CREATE = "brera-local-parent-create";

const localIdentities = new WeakMap<FileSystemDirectoryHandle, string>();
const localIdentityHandles = new Map<
  string,
  { readonly handle: WeakRef<FileSystemDirectoryHandle>; readonly name: string }
>();
const localIdentityFinalizers = new FinalizationRegistry<string>((identity) => {
  localIdentityHandles.delete(identity);
});
let localIdentityTail = Promise.resolve();

export function registerLocalIdentity(root: FileSystemDirectoryHandle): string {
  let identity = localIdentities.get(root);
  if (!identity) {
    identity = `local:${root.name}:${crypto.randomUUID()}`;
    localIdentities.set(root, identity);
  }
  localIdentityHandles.set(identity, { handle: new WeakRef(root), name: root.name });
  localIdentityFinalizers.unregister(root);
  localIdentityFinalizers.register(root, identity, root);
  return identity;
}

export function localProviderEntry(identity: string): {
  readonly handle: FileSystemDirectoryHandle;
  readonly scope: string;
} | undefined {
  const scoped = parseScopedIdentity(identity);
  if (scoped) {
    const entry = localProviderEntry(scoped.base);
    return entry && { handle: entry.handle, scope: `${entry.scope}\0${scoped.prefix}` };
  }
  const handle = localIdentityHandles.get(identity)?.handle.deref();
  return handle && { handle, scope: "" };
}

export async function persistentProviderIdentity(identity: string): Promise<string> {
  return (await persistentProviderIdentities(identity)).primary;
}

export function persistentProviderIdentities(identity: string): Promise<{ primary: string; aliases: string[] }> {
  const scoped = parseScopedIdentity(identity);
  if (scoped) {
    return persistentProviderIdentities(scoped.base).then(({ primary, aliases }) => ({
      primary: `${primary}\0${scoped.prefix}`,
      aliases: aliases.map((alias) => `${alias}\0${scoped.prefix}`),
    }));
  }
  const local = localIdentityHandles.get(identity);
  if (!local) return Promise.resolve({ primary: identity, aliases: [] });
  const handle = local.handle.deref();
  if (!handle) {
    localIdentityHandles.delete(identity);
    return Promise.resolve({ primary: identity, aliases: [] });
  }
  if (typeof handle.isSameEntry !== "function") return Promise.resolve({ primary: `local:${local.name}`, aliases: [] });
  const entry = { handle, name: local.name };
  return withLocalIdentityLock(() => {
    const result = localIdentityTail.then(() => resolvePersistentLocalIdentities(entry));
    localIdentityTail = result.then(() => undefined, () => undefined);
    return result;
  });
}

export function providerPhysicalLockIdentity(identity: string, signal?: AbortSignal): Promise<string> {
  signal?.throwIfAborted();
  const scoped = parseScopedIdentity(identity);
  if (scoped) {
    return providerPhysicalLockIdentity(scoped.base, signal).then((base) => `${base}\0${scoped.prefix}`);
  }
  const local = localIdentityHandles.get(identity);
  if (!local) return Promise.resolve(identity);
  const handle = local.handle.deref();
  if (!handle) {
    localIdentityHandles.delete(identity);
    return Promise.resolve(identity);
  }
  if (typeof handle.isSameEntry !== "function") return Promise.resolve(`local:${local.name}`);
  const entry = { handle, name: local.name };
  return withLocalIdentityLock(() => {
    const result = localIdentityTail.then(() => resolveConservativeLocalIdentity(entry));
    localIdentityTail = result.then(() => undefined, () => undefined);
    return result;
  }, signal);
}

export async function withProviderWriteLock<T>(
  identity: string,
  path: string,
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  const root = await providerPhysicalLockIdentity(identity, signal);
  return withLocalWriteLock(`${root}\0${path}`, async (assertOwned) => {
    await assertOwned();
    const result = await operation(assertOwned);
    await assertOwned();
    return result;
  }, signal);
}

export function withLocalWriteLock<T>(
  path: string,
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  const locks = (globalThis.navigator as Navigator & { locks?: LocalIdentityLockManager }).locks;
  return locks
    ? locks.request<T>(
        `brera-local-write:${path}`,
        { mode: "exclusive", ...(signal ? { signal } : {}) },
        () => operation(async () => signal?.throwIfAborted()),
      )
    : withLocalIdbLock(`brera-local-write:${path}`, operation, signal);
}

class LocalPhysicalStorageUnavailable extends Error {
  constructor(cause: unknown) { super("local physical lock storage is unavailable", { cause }); }
}

export async function withLocalPhysicalWriteLock<T>(
  root: FileSystemDirectoryHandle,
  identity: string,
  parent: FileSystemDirectoryHandle,
  name: string,
  path: string,
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  const locks = (globalThis.navigator as Navigator & { locks?: LocalIdentityLockManager }).locks;
  const identityKey = `${identity}\0${path}`;
  const run = async (): Promise<T> => {
    const keys = await localPhysicalKeys(root, parent, name, identityKey, signal);
    return acquireLocalPhysicalKeys(keys, 0, [], operation, locks, signal);
  };
  if (!locks) return run();
  try {
    return await locks.request(LOCAL_PHYSICAL_GATE, { mode: "shared", ...(signal ? { signal } : {}) }, run);
  } catch (error) {
    signal?.throwIfAborted();
    if (!(error instanceof LocalPhysicalStorageUnavailable)) throw error;
    return locks.request(LOCAL_PHYSICAL_GATE, { mode: "exclusive", ...(signal ? { signal } : {}) }, () =>
      withLocalWriteLock(identityKey, operation, signal));
  }
}

export async function withLocalParentCreationLock<T>(
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  const locks = (globalThis.navigator as Navigator & { locks?: LocalIdentityLockManager }).locks;
  const run = async (): Promise<T> => {
    let entered = false;
    try {
      return await withLocalIdbLock(LOCAL_PARENT_CREATE, (assertOwned) => {
        entered = true;
        return operation(assertOwned);
      }, signal);
    } catch (error) {
      signal?.throwIfAborted();
      if (!entered) throw new LocalPhysicalStorageUnavailable(error);
      throw error;
    }
  };
  if (!locks) return run();
  try {
    return await locks.request(LOCAL_PHYSICAL_GATE, { mode: "shared", ...(signal ? { signal } : {}) }, run);
  } catch (error) {
    signal?.throwIfAborted();
    if (!(error instanceof LocalPhysicalStorageUnavailable)) throw error;
    return locks.request(LOCAL_PHYSICAL_GATE, { mode: "exclusive", ...(signal ? { signal } : {}) }, () =>
      operation(async () => signal?.throwIfAborted()));
  }
}

async function localPhysicalKeys(
  root: FileSystemDirectoryHandle,
  parent: FileSystemDirectoryHandle,
  name: string,
  identityKey: string,
  signal?: AbortSignal,
): Promise<string[]> {
  let entered = false;
  try {
    return await withLocalIdbLock(LOCAL_PHYSICAL_REGISTRY, async (assertOwned) => {
      entered = true;
      const database = await localPhysicalStorage(openLocalIdentityDatabase, signal);
      try {
        const records = await localPhysicalStorage(() => localIdentityTransaction<LocalIdentityRecord[]>(
          database, "readonly", (store) => store.getAll(),
        ), signal);
        if (typeof root.isSameEntry !== "function") throw new Error("cannot compare selected directory handles");
        const keys = new Set([identityKey]);
        let foundRoot = false;
        for (const record of records) {
          signal?.throwIfAborted();
          if (typeof record?.id !== "string" || !record.id || !record.handle) {
            throw new Error("invalid saved local directory identity");
          }
          const sameRoot = await abortableLocalComparison(root.isSameEntry(record.handle), signal);
          foundRoot ||= sameRoot;
          const relative = await localPhysicalRelative(record.handle, parent, signal);
          if (sameRoot && relative === null) throw new Error("selected root no longer contains the target directory");
          if (relative !== null) addLocalPhysicalKeys(keys, record.id, relative, name);
        }
        if (!foundRoot) {
          const relative = await localPhysicalRelative(root, parent, signal);
          if (relative === null) throw new Error("selected root no longer contains the target directory");
          const id = crypto.randomUUID();
          await assertOwned();
          await localPhysicalStorage(() => localIdentityTransaction(database, "readwrite", (store) =>
            store.put({ id, handle: root } satisfies LocalIdentityRecord)), signal);
          addLocalPhysicalKeys(keys, id, relative, name);
        }
        return [...keys].sort();
      } finally { database.close(); }
    }, signal);
  } catch (error) {
    signal?.throwIfAborted();
    if (!entered) throw new LocalPhysicalStorageUnavailable(error);
    throw error;
  }
}

async function localPhysicalRelative(
  root: FileSystemDirectoryHandle,
  parent: FileSystemDirectoryHandle,
  signal?: AbortSignal,
): Promise<string[] | null> {
  signal?.throwIfAborted();
  if (typeof root.resolve !== "function") {
    if (typeof root.isSameEntry === "function" && await abortableLocalComparison(root.isSameEntry(parent), signal)) return [];
    throw new Error("cannot resolve a saved local directory identity");
  }
  const relative = await abortableLocalComparison(root.resolve(parent), signal);
  signal?.throwIfAborted();
  if (relative !== null && (!Array.isArray(relative) || relative.some((part) => typeof part !== "string"))) {
    throw new Error("invalid local directory resolution");
  }
  return relative;
}

function addLocalPhysicalKeys(keys: Set<string>, id: string, relative: readonly string[], name: string): void {
  const path = normalizePath([...relative, name].join("/"));
  keys.add(`local:${id}\0${path}`);
  keys.add(`physical:${id}\0${caseFoldPath(path)}`);
}

async function acquireLocalPhysicalKeys<T>(
  keys: readonly string[],
  index: number,
  owners: readonly (() => Promise<void>)[],
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  locks: LocalIdentityLockManager | undefined,
  signal?: AbortSignal,
): Promise<T> {
  if (index === keys.length) {
    return operation(async () => {
      signal?.throwIfAborted();
      for (const assertOwned of owners) await assertOwned();
    });
  }
  const name = `brera-local-write:${keys[index]!}`;
  const next = async (): Promise<T> => {
    let entered = false;
    try {
      return await withLocalIdbLock(name, (assertOwned) => {
        entered = true;
        return acquireLocalPhysicalKeys(keys, index + 1, [...owners, assertOwned], operation, locks, signal);
      }, signal);
    } catch (error) {
      signal?.throwIfAborted();
      if (!entered) throw new LocalPhysicalStorageUnavailable(error);
      throw error;
    }
  };
  return locks ? locks.request(name, { mode: "exclusive", ...(signal ? { signal } : {}) }, next) : next();
}

async function localPhysicalStorage<T>(operation: () => Promise<T>, signal?: AbortSignal): Promise<T> {
  try { return await operation(); } catch (error) {
    signal?.throwIfAborted();
    if (error instanceof DOMException && error.name === "DataCloneError") {
      throw new Error("cannot persist a selected local directory identity", { cause: error });
    }
    throw new LocalPhysicalStorageUnavailable(error);
  }
}

async function abortableLocalComparison<T>(promise: Promise<T>, signal?: AbortSignal): Promise<T> {
  if (!signal) return promise;
  signal.throwIfAborted();
  return new Promise((resolve, reject) => {
    const abort = () => reject(signal.reason);
    signal.addEventListener("abort", abort, { once: true });
    promise.then((value) => { signal.removeEventListener("abort", abort); resolve(value); }, (error) => {
      signal.removeEventListener("abort", abort);
      reject(error);
    });
  });
}

export async function withLocalIdbLock<T>(
  name: string,
  operation: (assertOwned: () => Promise<void>) => Promise<T>,
  signal?: AbortSignal,
): Promise<T> {
  const owner = crypto.randomUUID();
  signal?.throwIfAborted();
  while (!await acquireLocalIdbLock(name, owner)) await abortableDelay(LOCAL_LOCK_RETRY_MS, signal);
  let lost = false;
  let renewing = false;
  const renew = async (): Promise<boolean> => {
    if (lost) return false;
    const owned = await renewLocalIdbLock(name, owner);
    if (!owned) lost = true;
    return owned;
  };
  const timer = setInterval(() => {
    if (renewing) return;
    renewing = true;
    void renew().finally(() => { renewing = false; });
  }, LOCAL_LOCK_LEASE_MS / 3);
  (timer as unknown as { unref?: () => void }).unref?.();
  try {
    const assertOwned = async (): Promise<void> => {
      signal?.throwIfAborted();
      if (!await renew()) throw new Error("cross-tab local lock ownership was lost");
    };
    await assertOwned();
    return await operation(assertOwned);
  } finally {
    clearInterval(timer);
    await releaseLocalIdbLock(name, owner);
  }
}

function withLocalIdentityLock<T>(operation: () => Promise<T>, signal?: AbortSignal): Promise<T> {
  const locks = (globalThis.navigator as Navigator & { locks?: LocalIdentityLockManager }).locks;
  return locks
    ? locks.request<T>("brera-local-identity", { mode: "exclusive", ...(signal ? { signal } : {}) }, operation)
    : withLocalIdbLock("brera-local-identity", () => operation(), signal);
}

function abortableDelay(delay: number, signal?: AbortSignal): Promise<void> {
  if (!signal) return new Promise((resolve) => setTimeout(resolve, delay));
  signal.throwIfAborted();
  return new Promise((resolve, reject) => {
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", abort);
      resolve();
    }, delay);
    const abort = () => {
      clearTimeout(timer);
      reject(signal.reason);
    };
    signal.addEventListener("abort", abort, { once: true });
  });
}

function parseScopedIdentity(identity: string): { readonly base: string; readonly prefix: string } | null {
  if (!identity.startsWith("scoped:")) return null;
  const separator = identity.lastIndexOf("\0");
  if (separator <= "scoped:".length || separator === identity.length - 1) return null;
  const base = identity.slice("scoped:".length, separator);
  const prefix = identity.slice(separator + 1);
  try { return { base, prefix: normalizePath(prefix) }; } catch { return null; }
}

async function resolvePersistentLocalIdentities(local: {
  readonly handle: FileSystemDirectoryHandle;
  readonly name: string;
}): Promise<{ primary: string; aliases: string[] }> {
  const run = async (assertOwned: () => Promise<void>): Promise<{ primary: string; aliases: string[] }> => {
    const database = await openLocalIdentityDatabase();
    try {
      const records = await localIdentityTransaction<LocalIdentityRecord[]>(database, "readonly", (store) => store.getAll());
      const identities: string[] = [];
      for (const record of records) {
        if (typeof record?.id === "string" && record.handle && await local.handle.isSameEntry(record.handle)) {
          identities.push(`local:${record.id}`);
        }
      }
      if (identities.length) return { primary: identities[0]!, aliases: identities.slice(1) };
      const id = crypto.randomUUID();
      await assertOwned();
      await localIdentityTransaction(database, "readwrite", (store) =>
        store.put({ id, handle: local.handle } satisfies LocalIdentityRecord));
      return { primary: `local:${id}`, aliases: [] };
    } finally { database.close(); }
  };
  try {
    let entered = false;
    try {
      return await withLocalIdbLock(LOCAL_PHYSICAL_REGISTRY, (assertOwned) => {
        entered = true;
        return run(assertOwned);
      });
    } catch (error) {
      const locks = (globalThis.navigator as Navigator & { locks?: LocalIdentityLockManager }).locks;
      if (entered || !locks) throw error;
      return await locks.request(LOCAL_PHYSICAL_GATE, { mode: "exclusive" }, () => run(async () => {}));
    }
  } catch (error) {
    throw new Error("durable local identity storage is unavailable", { cause: error });
  }
}

async function resolveConservativeLocalIdentity(local: {
  readonly handle: FileSystemDirectoryHandle;
  readonly name: string;
}): Promise<string> {
  try { return (await resolvePersistentLocalIdentities(local)).primary; }
  catch { return `local:${local.name}`; }
}

function openLocalIdentityDatabase(): Promise<IDBDatabase> {
  return openIdbDatabase(LOCAL_IDENTITY_DATABASE, {
    version: 1,
    upgrade: ({ database }) => {
      if (!database.objectStoreNames.contains(LOCAL_IDENTITY_STORE)) {
        database.createObjectStore(LOCAL_IDENTITY_STORE, { keyPath: "id" });
      }
    },
  }).catch((error) => {
    if (error instanceof Error && error.message.includes("is blocked")) {
      throw new Error("local identity database is blocked", { cause: error });
    }
    throw error;
  });
}

function openLocalLockDatabase(): Promise<IDBDatabase> {
  return openIdbDatabase(LOCAL_LOCK_DATABASE, {
    version: 1,
    upgrade: ({ database }) => {
      if (!database.objectStoreNames.contains(LOCAL_LOCK_STORE)) {
        database.createObjectStore(LOCAL_LOCK_STORE, { keyPath: "name" });
      }
    },
  }).catch((error) => {
    if (error instanceof Error && error.message.includes("is blocked")) {
      throw new Error("local lock database is blocked", { cause: error });
    }
    throw error;
  });
}

async function acquireLocalIdbLock(name: string, owner: string): Promise<boolean> {
  const database = await openLocalLockDatabase();
  try { return await localLockTransaction(database, name, owner, "acquire"); }
  finally { database.close(); }
}

async function renewLocalIdbLock(name: string, owner: string): Promise<boolean> {
  try {
    const database = await openLocalLockDatabase();
    try { return await localLockTransaction(database, name, owner, "renew"); }
    finally { database.close(); }
  } catch { return false; }
}

async function releaseLocalIdbLock(name: string, owner: string): Promise<void> {
  try {
    const database = await openLocalLockDatabase();
    try { await localLockTransaction(database, name, owner, "release"); }
    finally { database.close(); }
  } catch {}
}

function localLockTransaction(database: IDBDatabase, name: string, owner: string, action: "acquire" | "renew" | "release"): Promise<boolean> {
  return new Promise((resolve, reject) => {
    const transaction = database.transaction(LOCAL_LOCK_STORE, "readwrite");
    const store = transaction.objectStore(LOCAL_LOCK_STORE);
    const request = store.get(name);
    let result = false;
    request.onsuccess = () => {
      const current = request.result as LocalLockRecord | undefined;
      if (action === "release") {
        if (current?.owner === owner) store.delete(name);
        result = true;
        return;
      }
      if (action === "renew") {
        if (current?.owner !== owner) return;
      } else if (current && current.owner !== owner && current.expiresAt > Date.now()) return;
      store.put({ name, owner, expiresAt: Date.now() + LOCAL_LOCK_LEASE_MS } satisfies LocalLockRecord);
      result = true;
    };
    request.onerror = () => reject(request.error ?? new Error("local lock request failed"));
    transaction.oncomplete = () => resolve(result);
    transaction.onerror = () => reject(transaction.error ?? new Error("local lock transaction failed"));
    transaction.onabort = () => reject(transaction.error ?? new Error("local lock transaction aborted"));
  });
}

function localIdentityTransaction<T>(database: IDBDatabase, mode: IDBTransactionMode, operation: (store: IDBObjectStore) => IDBRequest<T>): Promise<T> {
  return new Promise((resolve, reject) => {
    const transaction = database.transaction(LOCAL_IDENTITY_STORE, mode);
    const request = operation(transaction.objectStore(LOCAL_IDENTITY_STORE));
    let result: T;
    request.onsuccess = () => { result = request.result; };
    request.onerror = () => reject(request.error ?? new Error("local identity request failed"));
    transaction.oncomplete = () => resolve(result);
    transaction.onerror = () => reject(transaction.error ?? new Error("local identity transaction failed"));
    transaction.onabort = () => reject(transaction.error ?? new Error("local identity transaction aborted"));
  });
}
