import type { ZipEntry } from "./extension-zip.js";
import { openIdbDatabase, runIdbTransaction } from "./idb.js";
import { LocalFileProvider } from "./provider-local.js";
import { assertFileWriteSize, digestBytes, fileReadLimit } from "./provider-http.js";
import { equalBytes } from "./provider-internals.js";
import { compareEntries, foldPath, normalizePath } from "./provider-paths.js";
import { archiveResourceDigests } from "./provider-revision.js";
import { READ_WRITE_CAPABILITIES, type FileProvider, type ProviderEntry, type ScanBatch, type ScanBatchOptions } from "./provider-types.js";

interface Change {
  path: string;
  data: Blob | null;
}

const STORE = "files";
type Directory = Map<string, ProviderEntry>;

function addEntry(tree: Map<string, Directory>, path: string, archive?: ProviderEntry["archive"]) {
  let parent = "";
  for (const name of path.split("/")) {
    const child = parent ? parent + "/" + name : name;
    const key = foldPath(parent);
    const list = tree.get(key) ?? new Map<string, ProviderEntry>();
    const directory = child !== path;
    list.set(foldPath(child), { path: child, directory, ...(!directory && archive && { archive }) });
    tree.set(key, list);
    parent = child;
  }
}

export function zipDirectory(entries: readonly ZipEntry[]): Pick<FileProvider, "list"> {
  const tree = new Map<string, Directory>();
  for (const entry of entries) addEntry(tree, entry.path);
  return { list: async path => [...(tree.get(foldPath(path))?.values() ?? [])] };
}

export class ZipFileProvider implements FileProvider {
  readonly kind = "zip";
  readonly writable = true;
  readonly capabilities = READ_WRITE_CAPABILITIES;
  readonly identity: string;
  readonly #files = new Map<string, ZipEntry>();
  readonly #sourceDigests = new Map<string, string>();
  readonly #tree = new Map<string, Directory>();
  readonly #external: LocalFileProvider | undefined;
  #tail = Promise.resolve();

  constructor(id: string, entries: readonly ZipEntry[], prefix: string, readonly archiveDigest: string, external?: FileSystemDirectoryHandle) {
    this.identity = `zip:${id}`;
    this.#external = external ? new LocalFileProvider(external) : undefined;
    const root = prefix ? normalizePath(prefix) + "/" : "";
    for (const entry of entries) {
      if (root && !entry.path.startsWith(root)) continue;
      const path = normalizePath(entry.path.slice(root.length));
      const key = foldPath(path);
      if (this.#files.has(key)) throw new Error(`Duplicate ZIP path: ${path}`);
      this.#files.set(key, entry);
      addEntry(this.#tree, path, { digest: this.#digest(entry), bytes: entry.size });
    }
  }

  #digest(entry: ZipEntry): string {
    return `zip:${this.archiveDigest}:${entry.path}`;
  }

  async #transaction<T>(mode: IDBTransactionMode, operation: (store: IDBObjectStore) => IDBRequest<T>, signal?: AbortSignal) {
    const db = await openIdbDatabase("brera-zip-writes", {
      version: 1,
      upgrade: ({ database }) => { database.createObjectStore(STORE); },
      ...(signal && { signal }),
    });
    try {
      return await runIdbTransaction(db, STORE, mode, operation, signal);
    } finally { db.close(); }
  }

  async #changes(signal?: AbortSignal): Promise<Map<string, Change>> {
    const items = await this.#transaction<Change[]>("readonly", store =>
      store.getAll(IDBKeyRange.bound([this.identity], [this.identity, []])), signal);
    return new Map(items?.map(item => [foldPath(item.path), item]));
  }

  createScanBatch({ onEntry, verifyOnly }: ScanBatchOptions = {}): ScanBatch {
    let pending: Promise<Map<string, Change>> | undefined;
    const changes = (signal?: AbortSignal) => pending ??= this.#changes(signal);
    const externalPaths = new Set<string>();
    return {
      list: async (path, signal) => {
        const entries = await this.#list(path, await changes(signal), signal, externalPaths);
        if (onEntry) for (const _ of entries) onEntry();
        return entries;
      },
      readFile: async (path, signal) => {
        const key = foldPath(normalizePath(path));
        return this.#read(path, (await changes(signal)).get(key), externalPaths.has(key), signal);
      },
      readFileWithReceipt: async (path, { signal } = {}) => {
        const key = foldPath(normalizePath(path));
        const change = (await changes(signal)).get(key);
        const external = externalPaths.has(key);
        const immutable = !change && !external && this.#files.has(key);
        const known = verifyOnly && immutable && this.#sourceDigests.get(key);
        if (known) return { data: null, digest: known };
        const data = await this.#read(path, change, external, signal);
        const digest = data ? await digestBytes(data) : "missing";
        if (immutable) this.#sourceDigests.set(key, digest);
        return { data, digest };
      },
    };
  }

  async list(path: string, signal?: AbortSignal): Promise<ProviderEntry[]> {
    return this.#list(path, await this.#changes(signal), signal);
  }

  async #list(path: string, changes: Map<string, Change>, signal?: AbortSignal, externalPaths?: Set<string>): Promise<ProviderEntry[]> {
    signal?.throwIfAborted();
    const parent = normalizePath(path, true);
    const key = foldPath(parent);
    const entries = new Map(this.#tree.get(key));
    const prefix = key && key + "/";
    for (const [name, change] of changes) {
      if (!name.startsWith(prefix)) continue;
      if (!change.data) {
        entries.delete(name);
        continue;
      }
      const slash = change.path.indexOf("/", prefix.length);
      const child = slash < 0 ? change.path : change.path.slice(0, slash);
      entries.set(foldPath(child), { path: child, directory: slash >= 0 });
    }
    if (this.#external) for (const entry of await this.#external.list(parent, signal)) {
      const name = foldPath(entry.path);
      externalPaths?.add(name);
      entries.set(name, entry);
    }
    return [...entries.values()].sort(compareEntries);
  }

  async readFile(path: string, signal?: AbortSignal): Promise<Uint8Array | null> {
    path = normalizePath(path);
    const change = await this.#transaction<Change>("readonly", store => store.get([this.identity, foldPath(path)]), signal);
    return this.#read(path, change, true, signal);
  }

  async #read(path: string, change: Change | undefined, checkExternal: boolean, signal?: AbortSignal) {
    signal?.throwIfAborted();
    if (this.#external && checkExternal) {
      const data = await this.#external.readFile(path, signal);
      if (data !== null) return data;
    }
    if (change) return change.data ? new Uint8Array(await change.data.arrayBuffer()) : null;
    const entry = this.#files.get(foldPath(path));
    if (!entry) return null;
    if (entry.size > fileReadLimit(path)) throw new Error(`${path} exceeds byte limit`);
    const data = await entry.read(signal);
    archiveResourceDigests.set(data, this.#digest(entry));
    return data;
  }

  async #lock<T>(action: () => Promise<T>): Promise<T> {
    if (navigator.locks) return navigator.locks.request(this.identity + ":write", action);
    const previous = this.#tail;
    let release!: () => void;
    this.#tail = new Promise<void>(resolve => { release = resolve; });
    await previous;
    try { return await action(); } finally { release(); }
  }

  async #mutate(path: string, data: Uint8Array | null, expected: Uint8Array | null | undefined, signal?: AbortSignal): Promise<boolean> {
    path = normalizePath(path);
    if (data) assertFileWriteSize(path, data);
    const key = foldPath(path);
    return this.#lock(async () => {
      signal?.throwIfAborted();
      if (expected !== undefined) {
        const old = await this.readFile(path, signal);
        if (expected === null ? old !== null : !old || !equalBytes(old, expected)) return false;
      }
      if (this.#external) {
        const current = await this.#external.readFile(path, signal);
        if (current && expected !== undefined && (!expected || !equalBytes(current, expected))) return false;
        if (data) {
          if (current) return this.#external.writeFileIfUnchanged(path, data, current, signal);
          return this.#external.writeFileIfMissing(path, data, signal);
        }
        if (current && !await this.#external.deleteFileIfUnchanged(path, current, signal)) return false;
        if (!this.#files.has(key)) return true;
      }
      const record: Change = { path, data: data && new Blob([data.slice().buffer]) };
      await this.#transaction("readwrite", store => store.put(record, [this.identity, key]), signal);
      return true;
    });
  }

  async writeFile(path: string, data: Uint8Array, signal?: AbortSignal): Promise<void> {
    if (!await this.#mutate(path, data, undefined, signal)) throw new Error(`File changed during write: ${path}`);
  }

  async deleteFile(path: string, signal?: AbortSignal): Promise<void> {
    if (!await this.#mutate(path, null, undefined, signal)) throw new Error(`File changed during deletion: ${path}`);
  }

  writeFileIfUnchanged(path: string, data: Uint8Array, expected: Uint8Array, signal?: AbortSignal) {
    return this.#mutate(path, data, expected, signal);
  }

  writeFileIfMissing(path: string, data: Uint8Array, signal?: AbortSignal) {
    return this.#mutate(path, data, null, signal);
  }

  deleteFileIfUnchanged(path: string, expected: Uint8Array, signal?: AbortSignal) {
    return this.#mutate(path, null, expected, signal);
  }

  writeFileAtomic(path: string, data: Uint8Array, signal?: AbortSignal) {
    return this.writeFile(path, data, signal);
  }

  restoreFileIfOwned(path: string, data: Uint8Array, written: Uint8Array, signal?: AbortSignal) {
    return this.writeFileIfUnchanged(path, data, written, signal);
  }
}
