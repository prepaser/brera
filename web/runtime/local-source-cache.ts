import { deleteIdbDatabase, openIdbDatabase, runIdbTransaction } from "./idb.js";
import { localProviderEntry, persistentProviderIdentity } from "./provider-locks.js";

const DATABASE = "brera-local-sources";
const STORE = "folders";
const MAX_FOLDERS = 4;
const MAX_BYTES = 64 * 1024 * 1024;

interface Source {
  modified: number;
  data: Uint8Array;
}

function openDatabase(signal: AbortSignal) {
  return openIdbDatabase(DATABASE, {
    version: 1,
    upgrade: ({ database }) => database.createObjectStore(STORE),
    signal,
  });
}

class Folder {
  readonly #files = new Map<string, Source>();
  #bytes = 0;
  #changed = false;

  constructor(readonly key?: string, private readonly previous = new Map<string, Source>()) {}

  lookup(path: string, file: File): Uint8Array | undefined {
    const entry = this.#files.get(path) ?? this.previous.get(path);
    if (!entry || entry.modified !== file.lastModified || !(entry.data instanceof Uint8Array) || entry.data.byteLength !== file.size) return;
    this.remember(path, file, entry.data);
    return entry.data;
  }

  remember(path: string, file: File, data: Uint8Array): void {
    const previous = this.#files.get(path);
    if (previous?.data === data) return;
    this.#bytes -= previous?.data.byteLength ?? 0;
    this.#files.delete(path);
    if (!Number.isFinite(file.lastModified) || file.lastModified <= 0 || this.#bytes + data.byteLength > MAX_BYTES) return;
    this.#bytes += data.byteLength;
    const cached = this.previous.get(path);
    if (cached?.data === data) {
      this.#files.set(path, cached);
    } else {
      this.#changed = true;
      this.#files.set(path, { modified: file.lastModified, data: data.byteLength === data.buffer.byteLength ? data : data.slice() });
    }
  }

  async save(signal: AbortSignal): Promise<void> {
    const key = this.key;
    if (!key || (!this.#changed && this.previous.size === this.#files.size)) return;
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
        store.put(this.#files, key);
      }, signal);
    } finally {
      database.close();
    }
  }
}

async function loadFolder(identity: string, signal: AbortSignal): Promise<Folder> {
  if (!globalThis.indexedDB || !localProviderEntry(identity)?.handle.isSameEntry) return new Folder();
  const key = await persistentProviderIdentity(identity);
  const database = await openDatabase(signal);
  try {
    const previous = await runIdbTransaction<Map<string, Source>>(database, STORE, "readonly", store => store.get(key), signal);
    return new Folder(key, previous instanceof Map ? previous : undefined);
  } finally {
    database.close();
  }
}

export class LocalSourceCache {
  readonly #folders = new Map<string, Promise<Folder>>();

  constructor(private readonly signal: AbortSignal) {}

  static clear(): Promise<void> {
    return deleteIdbDatabase(DATABASE);
  }

  folder(identity: string): Promise<Folder> {
    let folder = this.#folders.get(identity);
    if (!folder) {
      folder = loadFolder(identity, this.signal).catch(() => new Folder());
      this.#folders.set(identity, folder);
    }
    return folder;
  }

  async save(): Promise<void> {
    for (const pending of this.#folders.values()) {
      const folder = await pending;
      await folder.save(this.signal).catch(() => {});
      this.signal.throwIfAborted();
    }
    this.#folders.clear();
  }
}
