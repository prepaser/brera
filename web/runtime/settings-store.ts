const DATABASE = "brera-settings";
const STORE = "settings";
const KEY = "runtime";
import { openIdbDatabase, runIdbTransaction } from "./idb.js";
import { withLocalIdbLock } from "./provider-locks.js";

function nativeStorage(): {
  readonly nonce: string;
  readonly begin: NonNullable<typeof globalThis.breraDesktopBeginSettingsWriter>;
  readonly read: NonNullable<typeof globalThis.breraDesktopReadSettings>;
  readonly write: NonNullable<typeof globalThis.breraDesktopWriteSettings>;
  readonly compare: NonNullable<typeof globalThis.breraDesktopCompareSettings>;
} | null {
  const nonce = globalThis.__BRERA_DESKTOP_NONCE__;
  const begin = globalThis.breraDesktopBeginSettingsWriter;
  const read = globalThis.breraDesktopReadSettings;
  const write = globalThis.breraDesktopWriteSettings;
  const compare = globalThis.breraDesktopCompareSettings;
  return nonce && read && begin && write && compare ? { nonce, begin, read, write, compare } : null;
}

export function nativeSettingsAvailable(): boolean {
  return nativeStorage() !== null;
}

const NATIVE_BINARY = "__breraArrayBuffer";
const retainedNativeBuffers = new WeakSet<ArrayBuffer>();
const encodedNativeBuffers = new WeakMap<ArrayBuffer, string>();

export function cacheImmutableNativeSettingsBuffer(buffer: ArrayBuffer): void {
  if (nativeStorage()) retainedNativeBuffers.add(buffer);
}
const pendingWrites = new Map<string, Promise<void>>();
const pendingNativeWrites = new Set<Promise<void>>();
const settingsLockTails = new Map<string, Promise<void>>();
let nativeEpochReady: Promise<number> | null = null;
let nativeSequence = 0;

export async function withSettingsLock<T>(
  key: string,
  operation: () => Promise<T>,
): Promise<T> {
  const locks = (globalThis.navigator as (Navigator & {
    locks?: { request<T>(name: string, options: { mode: "exclusive" }, callback: () => Promise<T>): Promise<T> };
  }) | undefined)?.locks;
  const name = `brera-settings:${key}`;
  if (locks) return locks.request(name, { mode: "exclusive" }, operation);
  if (typeof globalThis.indexedDB !== "undefined") {
    return withLocalIdbLock(name, () => operation());
  }
  const previous = settingsLockTails.get(name) ?? Promise.resolve();
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  const tail = previous.then(() => held);
  settingsLockTails.set(name, tail);
  await previous;
  try {
    return await operation();
  } finally {
    release();
    if (settingsLockTails.get(name) === tail) settingsLockTails.delete(name);
  }
}

function nativeEncode(value: unknown): string {
  const encoded = JSON.stringify(value, (_key, nested) => {
    if (!(nested instanceof ArrayBuffer)) return nested;
    let encoded = retainedNativeBuffers.has(nested) ? encodedNativeBuffers.get(nested) : undefined;
    if (encoded === undefined) {
      const bytes = new Uint8Array(nested);
      let binary = "";
      for (let offset = 0; offset < bytes.length; offset += 0x8000) {
        binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
      }
      encoded = btoa(binary);
      if (retainedNativeBuffers.has(nested)) encodedNativeBuffers.set(nested, encoded);
    }
    return { [NATIVE_BINARY]: encoded };
  });
  if (encoded === undefined) throw new Error("settings value is not serializable");
  return encoded;
}

function nativeDecode<T>(value: string): T {
  return JSON.parse(value, (_key, nested) => {
    if (!nested || typeof nested !== "object" || typeof nested[NATIVE_BINARY] !== "string") return nested;
    const binary = atob(nested[NATIVE_BINARY]);
    const bytes = new Uint8Array(binary.length);
    for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index);
    encodedNativeBuffers.set(bytes.buffer, nested[NATIVE_BINARY]);
    return bytes.buffer;
  }) as T;
}

function nextNativeSequence(): number {
  nativeSequence += 1;
  return nativeSequence;
}

function ensureNativeWriter(native: NonNullable<ReturnType<typeof nativeStorage>>): Promise<number> {
  if (!nativeEpochReady) {
    nativeEpochReady = native.begin(native.nonce).catch((error) => {
      nativeEpochReady = null;
      throw error;
    });
  }
  return nativeEpochReady;
}

async function readSettingsValue<T>(key: string): Promise<T | null> {
  const native = nativeStorage();
  if (native) {
    await ensureNativeWriter(native);
    const value = await native.read(key, native.nonce);
    return value ? nativeDecode<T>(value) : null;
  }
  const database = await openSettingsDatabase();
  try {
    const value = await runIdbTransaction<T | undefined>(
      database,
      STORE,
      "readonly",
      (store) => store.get(key),
    );
    return value ?? null;
  } finally {
    database.close();
  }
}

export async function readSettings<T>(key = KEY): Promise<T | null> {
  try {
    return await readSettingsValue<T>(key);
  } catch {
    return null;
  }
}

export function readSettingsStrict<T>(key = KEY): Promise<T | null> {
  return readSettingsValue<T>(key);
}

export function writeSettings(value: unknown, key = KEY): Promise<void> {
  if (nativeStorage()) {
    // Dispatch each native write immediately; the bridge rejects an older
    // epoch or sequence that finishes after a newer one.
    const result = writeSettingsNow(value, key);
    pendingNativeWrites.add(result);
    void result.finally(() => {
      pendingNativeWrites.delete(result);
    }).catch(() => undefined);
    return result;
  }
  const previous = pendingWrites.get(key) ?? Promise.resolve();
  const result = previous.catch(() => undefined).then(() => writeSettingsNow(value, key));
  pendingWrites.set(key, result);
  void result.finally(() => {
    if (pendingWrites.get(key) === result) pendingWrites.delete(key);
  }).catch(() => undefined);
  return result;
}

export const SKIP_SETTINGS_UPDATE = Symbol("skip settings update");
type SettingsUpdater<T> = (value: T | null) => T | typeof SKIP_SETTINGS_UPDATE | Promise<T | typeof SKIP_SETTINGS_UPDATE>;

export function updateSettings<T>(key: string, updater: (value: T | null) => T | Promise<T>, signal?: AbortSignal): Promise<T>;
export function updateSettings<T>(key: string, updater: SettingsUpdater<T>, signal?: AbortSignal): Promise<T | null>;
export function updateSettings<T>(key: string, updater: SettingsUpdater<T>, signal?: AbortSignal): Promise<T | null> {
  const native = nativeStorage();
  const operation = native
    ? updateNativeSettings<T>(native, key, updater, signal)
    : withSettingsLock(key, () => updateBrowserSettings(key, updater, signal));
  const tracked = Promise.resolve(operation);
  pendingUpdates.add(tracked);
  void tracked.finally(() => {
    pendingUpdates.delete(tracked);
  }).catch(() => undefined);
  return tracked;
}

const pendingUpdates = new Set<Promise<unknown>>();

export async function flushSettingsWrites(): Promise<void> {
  let failure: unknown;
  let failed = false;
  while (pendingWrites.size > 0 || pendingNativeWrites.size > 0 || pendingUpdates.size > 0) {
    const writes = [...pendingWrites.values(), ...pendingNativeWrites, ...pendingUpdates];
    const settled = await Promise.allSettled(writes);
    for (const result of settled) {
      if (result.status === "rejected" && !failed) {
        failed = true;
        failure = result.reason;
      }
    }
  }
  if (failed) throw failure;
}

async function updateNativeSettings<T>(
  native: NonNullable<ReturnType<typeof nativeStorage>>,
  key: string,
  updater: SettingsUpdater<T>,
  signal?: AbortSignal,
): Promise<T | null> {
  signal?.throwIfAborted();
  const epoch = await ensureNativeWriter(native);
  for (let attempt = 0; attempt < 4; attempt += 1) {
    signal?.throwIfAborted();
    const raw = await native.read(key, native.nonce);
    const value = raw ? nativeDecode<T>(raw) : null;
    const next = await updater(value);
    signal?.throwIfAborted();
    if (next === SKIP_SETTINGS_UPDATE) {
      if (await native.read(key, native.nonce) === raw) return value;
      continue;
    }
    if (await native.compare(key, raw, nativeEncode(next), epoch, nextNativeSequence(), native.nonce)) return next;
  }
  throw new Error("settings changed while updating; retry the operation");
}

function openSettingsDatabase(): Promise<IDBDatabase> {
  return openIdbDatabase(DATABASE, {
    version: 1,
    upgrade: ({ database }) => {
      if (!database.objectStoreNames.contains(STORE)) database.createObjectStore(STORE);
    },
  });
}

function nextRevision(revision: unknown): number {
  return typeof revision === "number" && Number.isSafeInteger(revision) && revision < Number.MAX_SAFE_INTEGER
    ? revision + 1
    : 1;
}

async function updateBrowserSettings<T>(key: string, updater: SettingsUpdater<T>, signal?: AbortSignal): Promise<T | null> {
  signal?.throwIfAborted();
  const database = await openSettingsDatabase();
  const revisionKey = ["brera-settings-revision", key];
  try {
    for (let attempt = 0; attempt < 4; attempt += 1) {
      await pendingWrites.get(key)?.catch(() => undefined);
      let valueRequest!: IDBRequest<unknown>;
      let revisionRequest!: IDBRequest<unknown>;
      await runIdbTransaction(database, STORE, "readonly", (store) => {
        valueRequest = store.get(key);
        revisionRequest = store.get(revisionKey);
        return [valueRequest, revisionRequest];
      }, signal);
      const value = (valueRequest.result ?? null) as T | null;
      const revision = revisionRequest.result;
      const next = await updater(value);
      await pendingWrites.get(key)?.catch(() => undefined);
      let matched = false;
      await runIdbTransaction(database, STORE, "readwrite", (store, _transaction, track) => {
        const current = store.get(revisionKey);
        current.addEventListener("success", () => {
          if (current.result !== revision) return;
          matched = true;
          if (next === SKIP_SETTINGS_UPDATE || (key === KEY && !shouldReplaceRuntimeSettings(next, value))) return;
          track(store.put(next, key));
          track(store.put(nextRevision(revision), revisionKey));
        });
        return current;
      }, signal);
      if (matched) return next === SKIP_SETTINGS_UPDATE ? value : next;
    }
    throw new Error("settings changed while updating; retry the operation");
  } finally {
    database.close();
  }
}

async function writeSettingsNow(value: unknown, key: string): Promise<void> {
  const native = nativeStorage();
  if (native) {
    const epoch = await ensureNativeWriter(native);
    await native.write(key, nativeEncode(value), epoch, nextNativeSequence(), native.nonce);
    return;
  }
  const database = await openSettingsDatabase();
  const revisionKey = ["brera-settings-revision", key];
  try {
    await runIdbTransaction(database, STORE, "readwrite", (store, _transaction, track) => {
      const revision = store.get(revisionKey);
      revision.addEventListener("success", () => {
        const write = (): void => {
          track(store.put(value, key));
          track(store.put(nextRevision(revision.result), revisionKey));
        };
        if (key !== KEY) {
          write();
          return;
        }
        const current = track(store.get(key));
        current.addEventListener("success", () => {
          if (shouldReplaceRuntimeSettings(value, current.result)) write();
        });
      });
      return revision;
    });
  } finally {
    database.close();
  }
}

function shouldReplaceRuntimeSettings(next: unknown, current: unknown): boolean {
  const nextSavedAt = runtimeSavedAt(next);
  const currentSavedAt = runtimeSavedAt(current);
  if (currentSavedAt !== null && nextSavedAt === null) return false;
  return nextSavedAt === null || currentSavedAt === null || nextSavedAt >= currentSavedAt;
}

function runtimeSavedAt(value: unknown): number | null {
  if (!value || typeof value !== "object" || Array.isArray(value)) return null;
  const savedAt = (value as { savedAt?: unknown }).savedAt;
  return typeof savedAt === "number" && Number.isSafeInteger(savedAt) && savedAt >= 0
    ? savedAt
    : null;
}
