import { deleteIdbDatabase, openIdbDatabase, runIdbTransaction } from "./idb.js";
import { localProviderEntry, persistentProviderIdentity } from "./provider-locks.js";
import { digestBytes } from "./provider-digest.js";

const DATABASE = "brera-local-sources";
const STORE = "folders";
const MAX_FOLDERS = 4;
const MAX_BYTES = 64 * 1024 * 1024;
const CHECKPOINT_MS = 15_000;

let writing = Promise.resolve();

interface Source {
  modified: number;
  data: Uint8Array;
}

class SourceSizeHeap {
  readonly #items: string[] = [];
  readonly #positions = new Map<string, number>();

  constructor(private readonly files: Map<string, Source>) {
    for (const path of files.keys()) this.add(path);
  }

  private larger(a: string, b: string): boolean {
    const difference = this.files.get(a)!.data.byteLength - this.files.get(b)!.data.byteLength;
    return difference > 0 || (difference === 0 && a > b);
  }

  private swap(a: number, b: number): void {
    const items = this.#items;
    [items[a], items[b]] = [items[b]!, items[a]!];
    this.#positions.set(items[a]!, a);
    this.#positions.set(items[b]!, b);
  }

  private up(index: number): number {
    while (index > 0) {
      const parent = Math.floor((index - 1) / 2);
      if (!this.larger(this.#items[index]!, this.#items[parent]!)) break;
      this.swap(index, parent);
      index = parent;
    }
    return index;
  }

  private down(index: number): void {
    for (;;) {
      const left = index * 2 + 1;
      if (left >= this.#items.length) return;
      const right = left + 1;
      const largest = right < this.#items.length && this.larger(this.#items[right]!, this.#items[left]!) ? right : left;
      if (!this.larger(this.#items[largest]!, this.#items[index]!)) return;
      this.swap(index, largest);
      index = largest;
    }
  }

  add(path: string): void {
    this.#positions.set(path, this.#items.length);
    this.#items.push(path);
    this.up(this.#items.length - 1);
  }

  remove(path: string): void {
    const index = this.#positions.get(path);
    if (index === undefined) return;
    const last = this.#items.length - 1;
    this.swap(index, last);
    this.#items.pop();
    this.#positions.delete(path);
    if (index < last) this.down(this.up(index));
  }

  largest(): string | undefined { return this.#items[0]; }
}

function openDatabase(signal?: AbortSignal) {
  return openIdbDatabase(DATABASE, {
    version: 1,
    upgrade: ({ database }) => database.createObjectStore(STORE),
    ...(signal && { signal }),
  });
}

class Folder {
  readonly #files = new Map<string, Source>();
  #sizes?: SourceSizeHeap;
  readonly #seen = new Set<string>();
  #bytes = 0;
  #changed = 0;
  #queued = 0;
  #checkpointAt = performance.now() + CHECKPOINT_MS;

  constructor(readonly key?: string, private readonly previous = new Map<string, Source>()) {
    for (const [path, entry] of previous) {
      if (!(entry?.data instanceof Uint8Array) || !Number.isFinite(entry.modified) || entry.modified <= 0 || this.#bytes + entry.data.byteLength > MAX_BYTES) continue;
      this.#files.set(path, entry);
      this.#bytes += entry.data.byteLength;
    }
  }

  private remove(path: string): void {
    const entry = this.#files.get(path);
    if (!entry) return;
    this.#sizes?.remove(path);
    this.#files.delete(path);
    this.#bytes -= entry.data.byteLength;
  }

  lookup(path: string, file: File): Uint8Array | undefined {
    this.#seen.add(path);
    const entry = this.#files.get(path) ?? this.previous.get(path);
    if (!entry || entry.modified !== file.lastModified || !(entry.data instanceof Uint8Array) || entry.data.byteLength !== file.size) {
      this.remove(path);
      return;
    }
    return this.remember(path, file, entry.data);
  }

  remember(path: string, file: File, data: Uint8Array): Uint8Array {
    this.#seen.add(path);
    const previous = this.#files.get(path);
    if (previous?.data === data) return data;
    this.remove(path);
    if (!Number.isFinite(file.lastModified) || file.lastModified <= 0 || data.byteLength > MAX_BYTES) return data;
    if (this.#bytes + data.byteLength > MAX_BYTES) {
      this.#sizes ??= new SourceSizeHeap(this.#files);
      const largest = this.#sizes.largest();
      if (largest === undefined) return data;
      const size = this.#files.get(largest)!.data.byteLength;
      if (data.byteLength > size || (data.byteLength === size && path >= largest)) return data;
      this.remove(largest);
    }
    this.#bytes += data.byteLength;
    const cached = this.previous.get(path);
    if (cached?.data === data) {
      this.#files.set(path, cached);
    } else {
      this.#changed++;
      this.#files.set(path, { modified: file.lastModified, data: data.byteLength === data.buffer.byteLength ? data : data.slice() });
      // Each write snapshots the folder. Double the interval in files to bound copying.
      if (this.#changed >= this.#queued * 2 && performance.now() >= this.#checkpointAt) this.checkpoint();
    }
    this.#sizes?.add(path);
    return this.#files.get(path)!.data;
  }

  readonly checkpoint = (): void => {
    if (!this.key || this.#queued === this.#changed) return;
    this.#queued = this.#changed;
    this.#checkpointAt = performance.now() + CHECKPOINT_MS;
    this.#enqueue(this.key, { partialBytes: this.#bytes });
  };

  async save(signal: AbortSignal): Promise<void> {
    for (const path of this.#files.keys()) if (!this.#seen.has(path)) this.remove(path);
    let changed = this.previous.size !== this.#files.size;
    if (!changed) {
      for (const [path, entry] of this.#files) {
        if (this.previous.get(path) === entry) continue;
        changed = true;
        break;
      }
    }
    if (this.key && changed) {
      await this.#enqueue(this.key, { signal });
    }
    signal.removeEventListener("abort", this.checkpoint);
  }

  #enqueue(key: string, options: SaveOptions): Promise<void> {
    const files = new Map(this.#files);
    writing = writing.then(() => saveFolder(key, files, options)).catch(() => {});
    return writing;
  }
}

type SaveOptions = { signal: AbortSignal } | { partialBytes: number };

async function saveFolder(key: string, files: Map<string, Source>, options: SaveOptions) {
  const signal = "signal" in options ? options.signal : undefined;
  const database = await openDatabase(signal);
  try {
    await runIdbTransaction(database, STORE, "readwrite", store => {
      const order = store.get("recent");
      order.onsuccess = () => {
        const oldKeys: string[] = Array.isArray(order.result) ? order.result : [];
        const keys = [key, ...oldKeys.filter(id => id !== key)];
        for (const old of keys.splice(MAX_FOLDERS)) store.delete(old);
        store.put(keys, "recent");
      };
      if (!("partialBytes" in options)) {
        store.put(files, key);
        return;
      }
      // Keep cached files that this scan hasn't reached yet.
      const previous = store.get(key);
      previous.onsuccess = () => {
        let bytes = options.partialBytes;
        const entries = previous.result instanceof Map ? previous.result : [];
        for (const [path, entry] of entries) {
          if (files.has(path) || !(entry?.data instanceof Uint8Array) || bytes + entry.data.byteLength > MAX_BYTES) continue;
          files.set(path, entry);
          bytes += entry.data.byteLength;
        }
        store.put(files, key);
      };
    }, signal);
  } finally {
    database.close();
  }
}

async function loadFolder(identity: string, signal: AbortSignal): Promise<Folder> {
  if (!globalThis.indexedDB || !localProviderEntry(identity)?.handle.isSameEntry) return new Folder();
  const key = await persistentProviderIdentity(identity);
  await writing;
  const database = await openDatabase(signal);
  try {
    const previous = await runIdbTransaction<Map<string, Source>>(database, STORE, "readonly", store => store.get(key), signal);
    const folder = new Folder(key, previous instanceof Map ? previous : undefined);
    signal.addEventListener("abort", folder.checkpoint, { once: true });
    return folder;
  } finally {
    database.close();
  }
}

export class LocalSourceCache {
  readonly #folders = new Map<string, Promise<Folder>>();
  readonly #digests = new WeakMap<Uint8Array, Promise<string>>();

  constructor(private readonly signal: AbortSignal, private readonly options: { persistent?: boolean } = {}) {}

  digest(data: Uint8Array): Promise<string> {
    let digest = this.#digests.get(data);
    if (!digest) this.#digests.set(data, digest = digestBytes(data));
    return digest;
  }

  static clear(): Promise<void> {
    const clear = writing.then(() => deleteIdbDatabase(DATABASE));
    writing = clear.catch(() => {});
    return clear;
  }

  folder(identity: string): Promise<Folder> {
    let folder = this.#folders.get(identity);
    if (!folder) {
      folder = this.options.persistent !== false
        ? loadFolder(identity, this.signal).catch(() => new Folder())
        : Promise.resolve(new Folder());
      this.#folders.set(identity, folder);
    }
    return folder;
  }

  async save(): Promise<void> {
    for (const pending of this.#folders.values()) {
      const folder = await pending;
      await folder.save(this.signal);
      this.signal.throwIfAborted();
    }
    this.#folders.clear();
  }

  discard(): void {
    this.#folders.clear();
  }
}
